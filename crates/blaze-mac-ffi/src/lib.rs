//! Blaze Viewer macOS FFI bridge (NS1, ADR-021) — a [`swift-bridge`] staticlib that exposes
//! the platform-neutral [`blaze_app_core::AppCore`] to a SwiftUI/AppKit host.
//!
//! **Shape** (mirrors the winit shell in `crates/blaze-app/src/main.rs`, the worked reference):
//! - The Swift host owns the `NSWindow` + `MTKView`/`CAMetalLayer` and the run loop.
//! - **Events in:** the host translates `NSEvent` / gesture recognizers / menu clicks into
//!   calls on [`AppCoreHandle`] (`key_down` / `key_up` / `focus_lost` / `tick` / …), which
//!   build the shell-neutral [`blaze_app_core::contract::CoreEvent`]s and call `AppCore::handle`.
//! - **Effects out:** the host pulls [`AppCoreHandle::next_effect`] **on the main actor**
//!   until `None` and executes each [`ffi::CoreEffectFfi`] (render, set title, wake, quit, …).
//!   A worker thread may only *schedule* a main-thread drain — never touch AppKit/render
//!   directly.
//!
//! **macOS-only.** The `swift-bridge` dependency and this whole module are target-gated, so
//! on Windows/Linux the crate compiles to an empty staticlib and the winit `blaze-app` build is
//! untouched.
//!
//! **Slice 1 (this file)** proves the event→effect round-trip against the real
//! `AppCore::handle` on a *headless* core (no surface, no photos yet). A live `CAMetalLayer`
//! surface, a real photo source, and the remaining effects/events are layered on in the
//! following NS1 slices — see `.taskmaster/docs/macos-native-ui-plan.md` (§NS1).
#![cfg(target_os = "macos")]
// The `#[swift_bridge::bridge]` macro emits `extern "C"` shims with same-type pointer casts
// (`*mut AppCoreHandle` → `*mut AppCoreHandle`); that's generated glue we can't edit, so allow
// the lint crate-wide rather than fail `clippy -D warnings`.
#![allow(clippy::unnecessary_cast)]

#[cfg(feature = "ffvideo")]
mod apple_speech;
mod browse;
#[cfg(feature = "ffvideo")]
mod library_sound;
mod on_device;
mod pdf_text;
mod photos;
#[cfg(any(debug_assertions, feature = "pretend-library"))]
mod pretend_library;
mod rename;
mod text_file;
use rename::{rename_capitals, rename_common_signs, rename_endings, rename_signs};
mod tools;
#[cfg(feature = "ffvideo")]
mod voice_networks;
use pdf_text::PdfTextInput;
use text_file::{page_picture_is_inside, text_dos_font, text_enabled, text_switch, web_links};
// The Quick Look extension's C ABI (task #172): beside the swift-bridge surface, not in it.
pub mod preview;
#[cfg(feature = "ffvideo")]
pub mod preview_song;
#[cfg(not(feature = "ffvideo"))]
mod preview_song_none;

use std::path::PathBuf;
use std::time::Instant;

use blaze_app_core::contract::{self, CoreEvent, Modifiers};
use blaze_app_core::dir_scan::ScanDialogRequest;
use blaze_app_core::engine;
use blaze_app_core::{Action, AppCore, BlazeKey, SecretString, Viewport};
use blaze_core::open::{Cursor, Source};
use blaze_core::ResidentRing;
use blaze_render::Renderer as _;

// NOTE (task #126 step 1): `SCAN_DIALOG_DELAY` and `struct DirScan` used to live here, and
// field-for-field identically in the winit shell. Both now live in the core
// (`blaze_app_core::dir_scan`), which owns the whole walk lifecycle — spawn, pump, supersession,
// cancel, and the slow-walk timer. This shell keeps only its own chrome.

// NOTE (task #126 step 2): `struct ArchiveLoad` lived here, field-for-field identical to
// the winit shell's copy. Both are gone; the core owns the open
// (`blaze_app_core::archive_open`), including the SecretString it carries.

/// The chapters among the rows of Details, whose times can be clicked (task #341).
#[derive(Default)]
struct ListedChapters {
    /// Whose they are.
    of: Option<(u64, usize)>,
    /// Where each one is among the rows, and in the list of chapters.
    rows: Vec<(usize, usize)>,
}

/// The opaque handle the Swift host holds — it owns the entire `AppCore` engine **plus the
/// shell's Rust half**: the scan/archive worker threads the `Begin*` effects spawn. Those
/// effects never cross to Swift — this crate handles them exactly like the winit shell
/// (`std::thread` + mpsc + generation guards), and `tick` polls the results back into
/// `AppCore::handle`. Swift only sees the genuinely native effects (title, dialogs,
/// clipboard, …).
pub struct AppCoreHandle {
    core: AppCore,
    /// What Delete in the menu of a row in Browse is about, from when it was opened, and a number for that menu.
    aimed: (u64, Option<blaze_app_core::browse_picks::ToTrash>),
    /// What somebody types a new name for.
    naming: Option<blaze_app_core::browse::Named>,
    /// The lines of the text file that `text_take` has read for the view (task #173).
    text: blaze_app_core::text_file::view::Frame,
    // Both worker handles and their generation counters now live on `AppCore` (task #126):
    // `core.dir_scan`, `core.archive_load`, and the single `core.bg` generation space they
    // share — which is what lets the core cancel a displaced worker of EITHER kind itself,
    // instead of each shell remembering to.
    /// The payload of an in-flight `WriteClipboard` effect. Stashed here (the drain emits a
    /// bare marker) because a `Vec<u8>` inside a transparent-enum payload is exactly the
    /// shape swift-bridge mis-generates (gotcha #3); the host pulls it via the
    /// `clipboard_*`/`take_clipboard_*` accessors instead.
    pending_clipboard: Option<contract::ClipboardPayload>,
    /// The latest `SetMenuState` payload (the drain emits a `MenuStateChanged` marker; the
    /// host pulls the whole struct via `menu_state()` — same stash pattern as the clipboard).
    last_menu_state: contract::MenuState,
    /// What the toolbar's slideshow button says. It counts along while `[` or `]` is held.
    last_slide_interval: std::time::Duration,
    /// What chrome dialog the host is currently showing — the mirror of the winit shell's
    /// `self.dialog.kind()` checks, so kind-guarded closes (a finished scan closes only a
    /// *Scanning* dialog) and the password retry-in-place work identically. Maintained at
    /// the `ShowDialog`/`CloseDialog` emit sites in `next_effect`. About isn't tracked (it's
    /// the standalone NSApp panel, not a dialog the flow manages).
    shown_dialog: Option<contract::DialogKind>,
    /// The text payload of the most recent `ShowDialog` (the confirm question, the password
    /// prompt, the loading/scanning headline) — the host pulls it via `dialog_message()`
    /// right after the marker (stash + pull, like the clipboard; gotcha #3).
    dialog_message: String,
    /// The question about deleting is only about the Trash, and not for good.
    confirm_to_trash: bool,
    /// The confirm is about what was thrown away in this session (task #412).
    confirm_trashed: bool,
    /// The albums in the list that's up.
    album_choices: Vec<blaze_app_core::library_change::AlbumChoice>,
    /// The inline error under the password field after a wrong attempt ("" = none) —
    /// pulled via `dialog_password_error()` with each `ShowDialog("password")`.
    password_error: String,
    /// The Shortcuts editor's draft keymap (NS2.6) — begun when the Settings window
    /// opens, edited via `keymap_capture`/`keymap_clear_slot`, applied live by
    /// `keymap_commit` after each edit gesture (auto-save), dropped when the window closes.
    keymap_draft: Option<blaze_app_core::keymap::Keymap>,
    keymap_dirty: bool,
    /// The transient editor note ("Moved ⌘C from Copy Image") — pulled after a capture.
    keymap_note: String,
    /// The name each held key was pressed with, for the shortcuts (task #343): the key monitor asks
    /// `key_pressed` and `key_released`, and a key's repeats and release keep that name.
    pressed_keys: blaze_app_core::PressedKeys,
    /// Flattened Help-panel rows `(is_header, text, shortcut)` (task #54, mac-first):
    /// snapshotted by `help_refresh` on a `PanelsChanged` marker, then read by the
    /// indexed `help_row_*` accessors — the keymap-editor pull pattern, avoiding a
    /// `Vec<struct>` FFI return. The native SwiftUI Help view renders from it.
    help_snapshot: Vec<(bool, String, String)>,
    /// The subtitle track picker's rows `(label, active)` (task #99) — snapshotted by
    /// `subtitle_picker_refresh` when the popover/menu is about to draw, then read by the
    /// indexed `subtitle_track_*` accessors. Same pull pattern as `help_snapshot`, for the
    /// same reason (`Vec<PickerRow>` can't cross back to Swift), plus one of its own: a
    /// snapshot is a *stable* list, so a probe landing between the host's `count()` and its
    /// `label(i)` calls can't shift the rows out from under a half-drawn menu.
    ///
    /// **A row's index is its index into `cycle_choices`** — that correspondence is what
    /// `select_subtitle_track(i)` relies on, and it's pinned by
    /// `rows_correspond_index_for_index_with_cycle_choices` in blaze-app-core.
    subtitle_picker_snapshot: Vec<(String, bool)>,
    /// The audio track picker's rows `(label, active)` (task #99) — same snapshot-then-read
    /// shape as `subtitle_picker_snapshot`, and stable for the same reason: `menuNeedsUpdate`
    /// must build a menu synchronously, so the rows cannot shift under a half-drawn one.
    audio_picker_snapshot: Vec<(String, bool)>,
    /// Flattened Inspector rows `(kind, a, b)` for the active tab (task #54): `kind` is
    /// 0 header, 1 label/value pair, 2 body paragraph, 3 status/muted; `a`/`b` are the
    /// text (pair = label/value, else `a` = text, `b` = ""). Snapshotted by
    /// `inspector_refresh` on a `PanelsChanged` marker, read by the indexed
    /// `inspector_row_*` accessors — same pull pattern as `help_snapshot`.
    inspector_snapshot: Vec<(u8, String, String)>,
    /// Per-row inline actions for `inspector_snapshot` (task #137): `(row_index, label,
    /// action_id)`, populated only for a Section heading that carries Copy buttons (the
    /// generation block's Copy prompt / Copy JSON|parameters). The flattened row tuple has no
    /// room for them, so they ride here and are read by the `inspector_row_action_*` accessors.
    /// Rebuilt with the snapshot each `inspector_refresh`.
    inspector_actions: Vec<(usize, String, String)>,
    inspector_chapters: ListedChapters,
    /// The same three for each tool that's on screen by itself (task #351), in `Tool::ALL`'s order.
    tool_rows: [tools::ToolRows; 4],
    /// The places that were last searched for in the transcript.
    /// Which recording it was found in, and where.
    transcript_found: (
        String,
        Vec<blaze_app_core::app_core_impl::transcript_tab::TranscriptPlace>,
    ),
    /// Export mode's panel model (task #89, rung 2), snapshotted by `export_refresh` on a
    /// `PanelsChanged` marker so the getters below read one consistent view.
    export_snapshot: Option<blaze_app_core::export_panel::ExportPanel>,
    /// Flattened folder-tree rows (task #54): the Finder tree ([`FsTree`]) for disk decks,
    /// or the v1 `folder_tree_panel` for archive/empty decks — snapshotted by `tree_refresh`
    /// on a `PanelsChanged` marker so the indexed accessors + actions share one stable view.
    tree_snapshot: TreeRows,
    /// The CLI's positional paths (task #78), stashed by [`apply_launch_args`]
    /// (Self::apply_launch_args) and consumed exactly once by
    /// [`open_launch_paths`](Self::open_launch_paths) after the canvas exists — the
    /// stash-pull pattern (clipboard/dialog), so `Vec<String>` never crosses back to Swift.
    pending_launch_paths: Vec<String>,
    /// The never-consumed copy of the CLI launch paths (see `launch_path_count`) —
    /// the host's Apple-Event echo filter reads it after the stash is consumed.
    launch_paths_record: Vec<String>,
    /// For what comes from other threads (task #88).
    waker: std::sync::Arc<crate::photos::Waker>,
    /// macOS is asking whether Blaze may see the photos.
    photos_question: crate::photos::Asking,
}

/// One flattened folder-tree row for the native list. `path` is the disk path (Finder
/// tree) used by the toggle/open actions; empty for v1 archive rows, which act by index.
#[derive(Clone)]
struct TreeRowFfi {
    name: String,
    depth: u32,
    is_current: bool,
    count: i64,
    has_children: bool,
    expanded: bool,
    loading: bool,
    is_up: bool,
    has_target: bool,
    /// An archive **leaf** row (task #108): draw a zipper icon, and a click opens the archive
    /// (the core's `fs_tree_open` routes it). Always `false` for folders and the up/legacy rows.
    is_archive: bool,
    path: std::path::PathBuf,
    /// An album, or a folder of them (task #88).
    album: Option<blaze_source::library::CollectionId>,
}

/// The rows of the folder tree's panel. Folders on a disk can be many thousands, so those are the core's own list, shared
/// and not copied, and a row is only made when somebody looks at it (task #311).
enum TreeRows {
    Listed(Vec<TreeRowFfi>),
    /// The folder above comes first, if there's one, and leads up a level. All the others are one deeper then.
    Folders(
        Option<String>,
        std::sync::Arc<Vec<blaze_app_core::fs_tree::Row>>,
    ),
}

impl TreeRows {
    fn len(&self) -> usize {
        match self {
            TreeRows::Listed(rows) => rows.len(),
            TreeRows::Folders(above, rows) => rows.len() + usize::from(above.is_some()),
        }
    }

    fn get(&self, i: usize) -> Option<std::borrow::Cow<'_, TreeRowFfi>> {
        use std::borrow::Cow;
        let (above, rows) = match self {
            TreeRows::Listed(rows) => return rows.get(i).map(Cow::Borrowed),
            TreeRows::Folders(above, rows) => (above, rows),
        };
        let shift = usize::from(above.is_some());
        if let (0, Some(name)) = (i, above) {
            return Some(Cow::Owned(TreeRowFfi {
                name: name.clone(),
                depth: 0,
                is_current: false,
                count: -1,
                has_children: false,
                expanded: false,
                loading: false,
                is_up: true,
                has_target: true,
                is_archive: false,
                path: std::path::PathBuf::new(),
                album: None,
            }));
        }
        let r = rows.get(i - shift)?;
        Some(Cow::Owned(TreeRowFfi {
            name: r.name.to_string(),
            depth: r.depth + shift as u32,
            is_current: r.is_current,
            count: r.count.map_or(-1, |c| c as i64),
            has_children: r.has_children,
            expanded: r.expanded,
            loading: r.loading,
            is_up: false,
            has_target: true,
            is_archive: r.is_archive,
            path: r.path.to_path_buf(),
            album: None,
        }))
    }

    /// The row of the folder or album on screen.
    fn current(&self) -> Option<usize> {
        match self {
            TreeRows::Listed(rows) => rows.iter().position(|r| r.is_current),
            TreeRows::Folders(above, rows) => {
                let at = rows.iter().position(|r| r.is_current);
                at.map(|i| i + usize::from(above.is_some()))
            }
        }
    }

    fn album(&self, i: usize) -> Option<blaze_source::library::CollectionId> {
        self.get(i).and_then(|r| r.album.clone())
    }
}

struct ChapterInput(Vec<blaze_decode::chapters::Chapter>);

fn new_chapter_input() -> ChapterInput {
    ChapterInput(Vec::new())
}

impl ChapterInput {
    fn add_chapter(&mut self, seconds: f64, title: &str) {
        if self.0.len() >= blaze_decode::chapters::MAX_CHAPTERS {
            return;
        }
        if let Ok(t) = std::time::Duration::try_from_secs_f64(seconds) {
            self.0.push(blaze_decode::chapters::Chapter::new(t, title));
        }
    }
}

/// As the Mac counts the sidebar's tabs.
fn tab_number(tab: blaze_app_core::overlay::InspectorTab) -> u8 {
    use blaze_app_core::overlay::InspectorTab::*;
    match tab {
        Details => 0,
        Text => 1,
        Describe => 2,
        Transcript => 3,
    }
}

/// A film out of an archive, in memory for as long as somebody holds this.
pub struct VideoBytes(std::sync::Arc<Vec<u8>>);

impl VideoBytes {
    fn video_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// The one character a key prints, as the key rule wants it: nothing for a dead key (an empty
/// string from the host) or for more than one character.
fn one_char(printed: &str) -> Option<char> {
    let mut chars = printed.chars();
    chars.next().filter(|_| chars.next().is_none())
}

/// The key a press counts as for the shortcuts (task #343), for the Shortcuts editor, which
/// holds nothing: what it records is what works. See `AppCoreHandle::key_pressed`.
fn shortcut_key_name(position: &str, printed: &str, command: bool) -> String {
    match BlazeKey::from_name(position) {
        Some(at) => blaze_app_core::shortcut_key(at, one_char(printed), command)
            .as_str()
            .to_string(),
        None => position.to_string(),
    }
}

impl AppCoreHandle {
    /// Construct the real engine (decode pool, user settings + keymap, HUD compositor) at
    /// the given drawable size (`width`×`height` in physical pixels, `scale` = backing
    /// scale factor) — see [`AppCore::new_host`]. The deck starts empty; `open_path` /
    /// `attach_layer` bring photos + the surface.
    fn new(width: u32, height: u32, scale: f32) -> AppCoreHandle {
        let mut core = AppCore::new_host(Viewport {
            width,
            height,
            scale_factor: scale,
        });
        if in_a_swift_test() {
            core.persist_prefs = false;
            core.settings = blaze_app_core::settings::Settings::default();
            core.browse = Default::default(); // nor how whoever runs this left Browse
            blaze_app_core::delete::leave_the_trash_alone(); // nor their Trash
        }
        // This host presents the Help panel + the empty-state Open panel natively
        // (task #54, mac-first): the core suppresses their HUD rasterization and signals
        // via PanelsChanged. The tree and Inspector opt in with their own flags as their
        // native presenters land.
        core.native_help = true;
        core.native_open = true;
        core.native_inspector = true;
        core.native_tree = true;
        core.native_thumbs = true; // the SwiftUI Thumbnails strip (task #83)
        core.native_toast = true;
        core.draws_text_pages();
        core.rename_many.has_dialog = true; // task #369
        core.rename_many.has_window = true;
        core.native_info = true;
        core.shows_dates = true;
        core.native_play = true;
        // AI describe / Ask can use Apple's on-device model (macOS 27+, task #44.5); the
        // core's policy asks it whether it's available each time.
        core.host_describer = Some(std::sync::Arc::new(on_device::AppleOnDevice));
        // Transcription with macOS's own engine (task #305), where there is one.
        #[cfg(feature = "ffvideo")]
        core.set_transcriber(Some(std::sync::Arc::new(apple_speech::MacSpeech)));
        // What this Mac may download, and keeps up to date (task #308).
        #[cfg(feature = "ffvideo")]
        if let Some(roots) = blaze_app_core::components::Roots::own() {
            let known = vec![&voice_networks::MODELS];
            core.components = blaze_app_core::components::Components::new(known, roots);
        }
        AppCoreHandle {
            text: Default::default(),
            core,
            aimed: (0, None),
            naming: None,
            pending_clipboard: None,
            last_menu_state: contract::MenuState::default(),
            last_slide_interval: std::time::Duration::ZERO,
            shown_dialog: None,
            dialog_message: String::new(),
            confirm_to_trash: false,
            confirm_trashed: false,
            album_choices: Vec::new(),
            password_error: String::new(),
            keymap_draft: None,
            pressed_keys: blaze_app_core::PressedKeys::default(),
            keymap_dirty: false,
            keymap_note: String::new(),
            help_snapshot: Vec::new(),
            subtitle_picker_snapshot: Vec::new(),
            audio_picker_snapshot: Vec::new(),
            inspector_snapshot: Vec::new(),
            inspector_actions: Vec::new(),
            inspector_chapters: Default::default(),
            tool_rows: Default::default(),
            transcript_found: Default::default(),
            export_snapshot: None,
            tree_snapshot: TreeRows::Listed(Vec::new()),
            pending_launch_paths: Vec::new(),
            launch_paths_record: Vec::new(),
            waker: Default::default(),
            photos_question: Default::default(),
        }
    }

    /// Snapshot the Help-panel model into `help_snapshot` for the indexed accessors —
    /// call on a `PanelsChanged` marker before reading `help_row_*`. Flattens the core's
    /// sections into header + shortcut rows.
    fn help_refresh(&mut self) {
        self.help_snapshot = self
            .core
            .help_panel()
            .sections
            .into_iter()
            .flat_map(|s| {
                std::iter::once((true, s.title, String::new()))
                    .chain(s.rows.into_iter().map(|(desc, sc)| (false, desc, sc)))
            })
            .collect();
    }

    /// Whether the native SwiftUI Help view should be shown (Help open, not Tab-hidden).
    fn help_visible(&self) -> bool {
        self.core.help_panel_visible()
    }

    // ── The subtitle track picker (task #99) ──────────────────────────────
    //
    // The playback bar's popover and the Playback ▸ Subtitles flyout both draw from this
    // snapshot: refresh once as the surface opens (`menuNeedsUpdate:` / the popover's
    // appear), then read the indexed accessors.

    /// Snapshot the subtitle picker's rows — call before reading `subtitle_track_*`.
    ///
    /// Cheap enough to call on every menu open (a catalog lookup and a few `format!`s), and
    /// that is the point: the list is per-file and must never be a stale push. See
    /// `menuNeedsUpdate(_:)` in MenuBar.swift.
    fn subtitle_picker_refresh(&mut self) {
        self.subtitle_picker_snapshot = self
            .core
            .subtitle_picker_rows()
            .into_iter()
            .map(|r| (r.label, r.active))
            .collect();
    }

    /// How many rows the picker has — **0 means offer nothing**, which is *not* the same
    /// claim as "this file has no subtitles". Pair it with `subtitle_tracks_known()`: 0 rows
    /// plus not-known means the probe is still reading. A file that genuinely has none still
    /// reports 1 — the Off row — because Off is a real choice, not the absence of one.
    fn subtitle_track_count(&self) -> usize {
        self.subtitle_picker_snapshot.len()
    }

    /// Row `i`'s label: "Off", or the shared `track_summary` line ("English · SubRip ·
    /// Forced"). Out-of-range → "" (defensive, like the keymap accessors).
    fn subtitle_track_label(&self, i: usize) -> String {
        self.subtitle_picker_snapshot
            .get(i)
            .map(|r| r.0.clone())
            .unwrap_or_default()
    }

    /// Is row `i` what is on screen right now (the tick)? Exactly one row is ever active.
    fn subtitle_track_active(&self, i: usize) -> bool {
        self.subtitle_picker_snapshot
            .get(i)
            .map(|r| r.1)
            .unwrap_or(false)
    }

    /// Has the track probe landed for the video on screen? `false` = "still reading" — draw
    /// that as *reading*, never as "no tracks".
    fn subtitle_tracks_known(&self) -> bool {
        self.core.subtitle_tracks_known()
    }

    /// Are subtitles switched on (the `C` state)? The picker button fills its icon on this.
    fn subtitles_on(&self) -> bool {
        self.core.subtitles_on()
    }

    /// Whether the bar has a button for a recording's words.
    fn offers_song_words(&self) -> bool {
        self.core.offers_song_words()
    }

    /// The words under a recording's cover: how high their place is, how far above the window's bottom, and the
    /// size of the letters, in points. Empty when they're off.
    fn song_words_place(&self) -> Vec<f32> {
        let words = self.core.song_words();
        words.map_or_else(Vec::new, |w| vec![w.height, w.bottom, w.font])
    }

    fn song_words(&self) -> String {
        let words = self.core.song_words();
        words.map_or_else(String::new, |w| w.lines.join("\n"))
    }

    // ── The audio track picker (task #99) ─────────────────────────────────
    //
    // Same snapshot-then-read shape as the subtitle picker. The difference is the tick: the
    // core cannot know what is coming out of the speakers, so the HOST reports it
    // (`set_active_audio_row`) and the core only formats.

    /// Snapshot the Playback ▸ Audio rows — call before reading `audio_track_*`.
    fn audio_picker_refresh(&mut self) {
        self.audio_picker_snapshot = self
            .core
            .audio_picker_rows()
            .into_iter()
            .map(|r| (r.label, r.active))
            .collect();
    }

    fn audio_track_count(&self) -> usize {
        self.audio_picker_snapshot.len()
    }

    fn audio_track_label(&self, i: usize) -> String {
        self.audio_picker_snapshot
            .get(i)
            .map(|r| r.0.clone())
            .unwrap_or_default()
    }

    fn audio_track_active(&self, i: usize) -> bool {
        self.audio_picker_snapshot
            .get(i)
            .map(|r| r.1)
            .unwrap_or(false)
    }

    /// Row `i` as an FFmpeg stream index (`-1` = not FFmpeg-located) — the sample-buffer
    /// route feeds this straight to `session_audio_set_track`.
    fn audio_track_ff_stream(&self, i: usize) -> i64 {
        self.core.audio_row_ff_stream(i)
    }

    /// Row `i`'s serialized `AVMediaSelectionOption` (empty = not AVFoundation-located) —
    /// the AVPlayer route rebuilds the option from this.
    ///
    /// The two routes speak different currencies (a stream index vs. a property list), and
    /// even `local_id` means different things per backend, so the host must dispatch on
    /// which one answers rather than assuming an ordinal.
    fn audio_track_av_plist(&self, i: usize) -> Vec<u8> {
        self.core.audio_row_av_plist(i)
    }

    /// The host reports which row it is **actually playing** (`-1` = unknown). Called on
    /// open and after every switch — including a refused one, which re-states the unchanged
    /// track so the tick can never drift from the speakers.
    fn set_active_audio_row(&mut self, row: i64) {
        self.core.set_active_audio_row(row);
        self.audio_picker_refresh();
    }

    fn choose_poster_audio(&mut self, row: usize) -> bool {
        let chosen = self.core.choose_poster_audio(row);
        if chosen {
            self.audio_picker_refresh();
        }
        chosen
    }

    /// The host reports a switch's outcome: toast, and refresh the tick. `ok == false`
    /// means the previous track is still playing — #99's confirmed-switch rule.
    fn audio_track_switched(&mut self, row: usize, ok: bool) {
        self.core.audio_track_switched(row, ok);
        self.audio_picker_refresh();
    }

    /// Apply row `i` — the index into the list the accessors above just described. Refreshes
    /// the snapshot so the tick has already moved when the caller redraws.
    fn select_subtitle_track(&mut self, i: usize) {
        self.core.select_subtitle_row(i);
        self.subtitle_picker_refresh();
    }

    /// Whether the native empty-state Open panel should be shown (no photos loaded).
    fn open_panel_visible(&self) -> bool {
        self.core.open_panel_visible()
    }

    /// The user-facing shortcut label for an action by its stable id (`"open_file"`,
    /// `"next"`, `"help"`, …) — the mac-symbol form (e.g. "⇧ O"), or "" if the id is
    /// unknown or the action is unbound. A generic primitive so native panels can show
    /// any binding (the empty-state welcome tips, and future surfaces) without a
    /// bespoke accessor each.
    fn action_shortcut(&self, id: &str) -> String {
        Action::from_id(id)
            .map(|a| self.core.help_shortcut(a))
            .unwrap_or_default()
    }

    /// The tooltip for a toolbar button: its name, the action's key, and for Previous and Next
    /// what holding does (task #242).
    fn toolbar_tip(&self, name: &str, id: &str) -> String {
        let key = self.action_shortcut(id);
        let tip = if key.is_empty() {
            name.to_string()
        } else {
            format!("{name} ({key})")
        };
        match Action::from_id(id) {
            Some(Action::Next | Action::Prev) => {
                format!("{tip} \u{b7} {}", blaze_app_core::nav_tip::HOLD_HINT)
            }
            _ => tip,
        }
    }

    fn help_row_count(&self) -> usize {
        self.help_snapshot.len()
    }

    /// A Help row is either a section header (`is_header`, `text` = section title) or a
    /// command row (`text` = description, `shortcut` = the key label). Out-of-range → a
    /// blank non-header row (defensive, like the keymap accessors).
    fn help_row_is_header(&self, i: usize) -> bool {
        self.help_snapshot.get(i).map(|r| r.0).unwrap_or(false)
    }

    fn help_row_text(&self, i: usize) -> String {
        self.help_snapshot
            .get(i)
            .map(|r| r.1.clone())
            .unwrap_or_default()
    }

    fn help_row_shortcut(&self, i: usize) -> String {
        self.help_snapshot
            .get(i)
            .map(|r| r.2.clone())
            .unwrap_or_default()
    }

    // ---- Inspector (Details / Text / Describe tabs) — the tabbed content panel (task
    // #54). Same pull pattern as Help: `PanelsChanged` → `inspector_refresh` → indexed
    // `inspector_row_*`. `inspector_visible` / `inspector_tab` drive the SwiftUI panel's
    // presence + selected segment; `inspector_show_tab` / `inspector_close` are the
    // tab-bar / ✕ actions.

    /// Whether the native SwiftUI Inspector should be shown (open on some tab, not hidden).
    fn inspector_visible(&self) -> bool {
        self.core.inspector_panel_visible()
    }

    /// The active tab: 0 = Details, 1 = Text, 2 = Describe, 3 = Transcript (Details when closed).
    fn inspector_tab(&self) -> u8 {
        tab_number(self.core.inspector_tab())
    }

    /// The ones that the file on screen has.
    fn inspector_tabs(&self) -> Vec<u8> {
        let tabs = self.core.inspector_tabs();
        tabs.into_iter().map(tab_number).collect()
    }

    // ---- The Transcript tab (task #293). Its text can be as long as a book, so it's only fetched when
    // `transcript_version` is another one. Places in a paragraph are in UTF-16, as Swift's text views count.

    fn transcript_version(&self) -> u64 {
        match self.core.inspector_snapshot() {
            blaze_app_core::panels::InspectorSnapshot::Transcript(t) => t.version,
            _ => 0,
        }
    }

    fn transcript_paragraphs(&self) -> Vec<String> {
        let paragraphs = &self.core.transcript_page().paragraphs;
        paragraphs.iter().map(|p| p.text()).collect()
    }

    /// Two for each paragraph: the heading above it, empty for none, and its time.
    fn transcript_headings(&self) -> Vec<String> {
        let headings = self.core.transcript_headings().into_iter();
        let pairs = headings.flat_map(|(heading, time)| [heading.unwrap_or_default(), time]);
        pairs.collect()
    }

    /// Four for each paragraph, if speakers are told apart (task #307): the voice, its color as a number, its name, and
    /// something if somebody gave it that name. Empty where nobody is known.
    fn transcript_speakers(&self) -> Vec<String> {
        let speakers = self.core.transcript_speakers().into_iter();
        let four = |s: Option<blaze_app_core::app_core_impl::speakers::Speaker>| {
            s.map_or_else(Default::default, |s| {
                let named = if s.named { "named" } else { "" };
                let (voice, color) = (s.voice.to_string(), s.color.to_string());
                [voice, color, s.name, named.into()]
            })
        };
        speakers.flat_map(four).collect()
    }

    /// What the menu has for it: 0 nothing, 1 the models have to be downloaded, 2 they're on their way, 3 off, 4 on.
    fn speakers_offer(&self) -> u8 {
        use blaze_app_core::app_core_impl::speakers::SpeakersOffer as Offer;
        match self.core.speakers_offer() {
            Offer::No => 0,
            Offer::Missing(_) => 1,
            Offer::Fetching(_) => 2,
            Offer::Off => 3,
            Offer::On => 4,
        }
    }

    /// In bytes, when they have to be downloaded.
    fn speakers_size(&self) -> u64 {
        use blaze_app_core::app_core_impl::speakers::SpeakersOffer;
        match self.core.speakers_offer() {
            SpeakersOffer::Missing(bytes) => bytes,
            _ => 0,
        }
    }

    /// While they're told apart, how far that is in percent, or -1.
    fn speakers_heard(&self) -> i32 {
        self.core.speakers_heard().map_or(-1, i32::from)
    }

    fn toggle_speakers(&mut self) {
        self.core.now = Instant::now();
        self.core.toggle_speakers();
    }

    /// Everywhere in the recording on screen. Nothing: its number again.
    fn name_speaker(&mut self, voice: u32, name: String) {
        self.core.now = Instant::now();
        self.core.name_speaker(voice as usize, &name);
    }

    fn transcript_status(&self) -> String {
        self.core.transcript_status()
    }

    /// All of it, to the clipboard.
    fn transcript_copy(&mut self) {
        self.core.now = Instant::now();
        self.core.copy_transcript();
    }

    /// The sentence that's heard: its paragraph, and from where to where. Empty for none.
    fn transcript_here(&self) -> Vec<u32> {
        let here = self.core.transcript_here();
        here.map_or_else(Vec::new, |(p, from, to)| self.in_utf16(p, from, to))
    }

    /// Go to the word there.
    fn transcript_go(&mut self, paragraph: u32, offset: u32) {
        self.core.now = Instant::now();
        let paragraph = paragraph as usize;
        let text = self.core.transcript_page().paragraphs.get(paragraph);
        let Some(text) = text.map(|p| p.text()) else {
            return;
        };
        let mut left = offset as usize;
        let mut letters = text.char_indices();
        let byte = letters.find_map(|(i, c)| {
            let here = left < c.len_utf16();
            left = left.saturating_sub(c.len_utf16());
            here.then_some(i)
        });
        self.core
            .transcript_go(paragraph, byte.unwrap_or(text.len()));
    }

    /// How often `what` is said. The first places are in `transcript_places` then.
    fn transcript_find(&mut self, what: String) -> usize {
        let (count, places) = self.core.transcript_find(&what);
        self.transcript_found = (self.transcript_item(), places);
        count
    }

    /// Five for each place in the list: the heading above it, empty for none, its time, and what's said before the
    /// words, the words and what's after them.
    fn transcript_places(&self) -> Vec<String> {
        let places = self.transcript_found.1.iter();
        let five = places.flat_map(|p| {
            let e = &p.excerpt;
            let heading = p.heading.clone().unwrap_or_default();
            [
                heading,
                p.time.clone(),
                e.before.clone(),
                e.hit.clone(),
                e.after.clone(),
            ]
        });
        five.collect()
    }

    fn transcript_go_to_place(&mut self, place: usize) {
        self.core.now = Instant::now();
        // Another recording may have come since.
        let (item, places) = &self.transcript_found;
        let still = *item == self.transcript_item();
        if let Some(at) = places.get(place).filter(|_| still).map(|p| p.excerpt.at) {
            self.core.transcript_go_to(at);
        }
    }

    /// The recording on screen: another text for another one.
    fn transcript_item(&self) -> String {
        let core = &self.core;
        core.displayed_item
            .map_or(String::new(), |i| format!("{} {i}", core.content_gen))
    }

    /// From 0 to 1, and 2 when there's no more to wait for.
    fn transcript_progress(&self) -> f64 {
        self.core.transcript_progress().unwrap_or(2.0)
    }

    /// The language it's transcribed in, as a tag, or nothing yet; and the one chosen in the menu, or nothing.
    fn transcription_language(&self) -> String {
        self.core.transcription_language().unwrap_or_default()
    }

    fn transcription_language_chosen(&self) -> String {
        let chosen = self.core.transcription_language_chosen();
        chosen.unwrap_or_default().to_string()
    }

    /// Nothing: as the file sounds.
    fn set_transcription_language(&mut self, language: String) {
        self.core.now = Instant::now();
        let language = Some(language.as_str()).filter(|l| !l.is_empty());
        self.core.set_transcription_language(language);
    }

    /// The file's own subtitles to read: two for each, its name, and "1" for the one that's shown.
    fn transcript_tracks(&self) -> Vec<String> {
        let tracks = self.core.transcript_tracks().into_iter();
        let two = |(_, name, shown)| [name, if shown { "1".into() } else { String::new() }];
        tracks.flat_map(two).collect()
    }

    /// Read one of those, or have the speech recognized: -1.
    fn transcript_choose(&mut self, track: i32) {
        use blaze_app_core::app_core_impl::transcript_tab::TextFrom;
        self.core.now = Instant::now();
        let tracks = self.core.transcript_tracks();
        let track = usize::try_from(track).ok().and_then(|t| tracks.get(t));
        let from = track.map_or(TextFrom::Speech, |t| TextFrom::Track(t.0));
        self.core.choose_transcript(from);
    }

    /// Why there's no text, if it can't be transcribed.
    fn transcript_trouble(&self) -> bool {
        use blaze_app_core::panels::{InspectorSnapshot, TranscriptState};
        match self.core.inspector_snapshot() {
            InspectorSnapshot::Transcript(t) => matches!(t.state, TranscriptState::Failed(_)),
            _ => false,
        }
    }

    fn in_utf16(&self, paragraph: usize, from: usize, to: usize) -> Vec<u32> {
        let text = self.core.transcript_page().paragraphs[paragraph].text();
        let count = |to: usize| text[..to].encode_utf16().count() as u32;
        vec![paragraph as u32, count(from), count(to)]
    }

    /// Switch the Inspector to a tab (tab-bar click) — *opens* it there, never toggles
    /// closed (unlike the T / D / ⇧I keys), so clicking the active tab is a no-op. The
    /// next tick kicks that tab's scan and signals the host.
    fn inspector_show_tab(&mut self, tab: u8) {
        self.core.now = Instant::now();
        let t = match tab {
            1 => blaze_app_core::overlay::InspectorTab::Text,
            2 => blaze_app_core::overlay::InspectorTab::Describe,
            3 => blaze_app_core::overlay::InspectorTab::Transcript,
            _ => blaze_app_core::overlay::InspectorTab::Details,
        };
        self.core.panels.open_inspector(t);
    }

    /// Close the Inspector (its ✕ button). The tick's visibility diff signals the host.
    fn inspector_close(&mut self) {
        self.core.panels.inspector = None;
    }

    /// Snapshot the active tab's content into `inspector_snapshot` for the indexed
    /// accessors — call on a `PanelsChanged` marker before reading `inspector_row_*`.
    fn inspector_refresh(&mut self) {
        let content = self.core.inspector_snapshot();
        let laid = tools::ToolRows::of(&content, self.core.listed_item());
        self.inspector_snapshot = laid.rows;
        self.inspector_actions = laid.actions;
        self.inspector_chapters = laid.chapters;
    }

    fn inspector_row_count(&self) -> usize {
        self.inspector_snapshot.len()
    }

    /// Row kind: 0 header, 1 label/value pair, 2 body paragraph, 3 status/muted,
    /// 4 sub-header (regular-weight span under a header, e.g. the folder path),
    /// 5 italic note (label + italic secondary explanation, task #137), 6 status that ends by itself,
    /// 7 a chapter: its time, for [`inspector_go`](Self::inspector_go), and its title.
    fn inspector_row_kind(&self, i: usize) -> u8 {
        self.inspector_snapshot.get(i).map(|r| r.0).unwrap_or(0)
    }

    /// Primary text: pair label, else the row's text.
    fn inspector_row_a(&self, i: usize) -> String {
        self.inspector_snapshot
            .get(i)
            .map(|r| r.1.clone())
            .unwrap_or_default()
    }

    /// Secondary text: pair value (empty for non-pairs).
    fn inspector_row_b(&self, i: usize) -> String {
        self.inspector_snapshot
            .get(i)
            .map(|r| r.2.clone())
            .unwrap_or_default()
    }

    /// The time of the chapter in row `i` was clicked (task #341).
    fn inspector_go(&mut self, i: usize) {
        let ListedChapters { of, rows } = &self.inspector_chapters;
        let chapter = rows.iter().find(|(row, _)| *row == i);
        if let Some((of, &(_, chapter))) = of.zip(chapter) {
            self.core.go_to_listed_chapter(of, chapter);
        }
    }

    /// How many inline actions row `i` carries (task #137) — non-zero only on a generation
    /// Section heading (Copy prompt / Copy JSON|parameters).
    fn inspector_row_action_count(&self, i: usize) -> usize {
        self.inspector_actions
            .iter()
            .filter(|(r, _, _)| *r == i)
            .count()
    }

    /// The label of row `i`'s `j`-th inline action.
    fn inspector_row_action_label(&self, i: usize, j: usize) -> String {
        self.inspector_actions
            .iter()
            .filter(|(r, _, _)| *r == i)
            .nth(j)
            .map(|(_, l, _)| l.clone())
            .unwrap_or_default()
    }

    /// The stable action id of row `i`'s `j`-th inline action — dispatch via `menu_action`.
    fn inspector_row_action_id(&self, i: usize, j: usize) -> String {
        self.inspector_actions
            .iter()
            .filter(|(r, _, _)| *r == i)
            .nth(j)
            .map(|(_, _, id)| id.clone())
            .unwrap_or_default()
    }

    // ---- Folder tree (⇧F, task #54) — the Finder-style resident browser (`FsTree`) for
    // disk decks, falling back to the v1 `folder_tree_panel` for archive/empty decks.
    // `tree_refresh` snapshots whichever is active into `tree_snapshot`; the indexed
    // `tree_row_*` accessors read it, and the toggle/open/extend actions resolve through
    // it. `tree_uses_fs` tells the host which interaction to render (chevrons vs flat).

    /// Whether the native SwiftUI folder tree should be shown (open, not Tab-hidden).
    fn tree_visible(&self) -> bool {
        self.core.tree_panel_visible()
    }

    /// Whether the Finder tree (chevron expand/collapse, name-to-open) is active — else
    /// the flat v1 archive tree (click-to-activate) is.
    fn tree_uses_fs(&self) -> bool {
        self.core.tree_is_fs() || self.core.library_open()
    }

    /// The rows are a photo library's albums (task #88).
    fn tree_is_library(&self) -> bool {
        self.core.library_open()
    }

    /// What kind of place an album row is: 0 none, 1 all photos, 2 favorites, 3 an album, 4 a folder
    /// of albums, 5 a heading, 6 the one that new albums can be made under, and from 10 on the media
    /// types, in the order of `MediaKind::ALL`.
    fn tree_row_album(&self, i: usize) -> u8 {
        use blaze_source::library::{CollectionId as C, MediaKind};
        match self.tree_snapshot.album(i) {
            None | Some(C::Burst(_)) => 0,
            Some(C::All) => 1,
            Some(C::Favorites) => 2,
            Some(C::Album(_)) => 3,
            Some(C::Folder(_)) => 4,
            Some(C::Albums) if self.core.library_can_change() => 6,
            Some(C::Albums | C::MediaTypes) => 5,
            Some(C::Media(kind)) => {
                let at = MediaKind::ALL.iter().position(|k| *k == kind);
                10 + at.unwrap_or_default() as u8
            }
        }
    }

    /// What to say about the album on screen when it has no photos, or "".
    fn empty_album(&self) -> String {
        self.core.empty_album().unwrap_or_default().to_string()
    }

    /// The album that the way out of a burst leads to. "" when no burst is open.
    fn burst_parent(&self) -> String {
        self.core.burst_parent()
    }

    /// The album of a row, if it can be renamed and have photos put in. For [`name_album`].
    ///
    /// [`name_album`]: Self::name_album
    fn tree_row_own_album(&self, i: usize) -> String {
        let album = self.tree_snapshot.album(i);
        let own = |a: &blaze_source::library::CollectionId| {
            self.core.library_can_change() && self.core.album_takes_photos(a)
        };
        match album.filter(own) {
            Some(blaze_source::library::CollectionId::Album(id)) => id.to_string(),
            _ => String::new(),
        }
    }

    /// The folder on disk that a row is. "" for anything else.
    fn tree_row_folder(&self, i: usize) -> String {
        let row = self.tree_snapshot.get(i).filter(|r| !r.is_archive);
        row.map_or(String::new(), |r| r.path.to_string_lossy().into_owned())
    }

    /// The row the panel should scroll to, or -1. Said once.
    fn tree_take_reveal(&mut self) -> i64 {
        let TreeRows::Listed(rows) = &self.tree_snapshot else {
            return -1; // no albums there
        };
        let rows = rows.iter().map(|r| r.album.clone());
        let row = self.core.take_album_to_reveal(rows);
        row.map_or(-1, |r| r as i64)
    }

    /// Ask for another name for this album. "" = for the name of a new one.
    fn name_album(&mut self, album: String) {
        self.core.now = Instant::now();
        let album = Some(album).filter(|a| !a.is_empty());
        self.core.name_album(album.map(Into::into));
    }

    /// The name of the album that gets another one, "" for a new album.
    fn naming(&self) -> String {
        self.core.naming().unwrap_or_default()
    }

    fn album_named(&mut self, title: String) {
        self.core.now = Instant::now();
        let answer = contract::DialogResult::AlbumNamed(title);
        self.core.handle(CoreEvent::DialogResolved(answer));
    }

    /// The Quick Sort key of a folder on disk or of an album, by its place, or -1.
    fn key_of_place(&self, place: &str, is_album: bool) -> i64 {
        let s = &self.core.settings;
        let at = match is_album {
            true => s.album_slots.iter().position(|a| a == place),
            false => {
                let folder = Some(std::path::Path::new(place));
                s.quick_sort
                    .iter()
                    .position(|s| s.folder.as_deref() == folder)
            }
        };
        at.map_or(-1, |i| i as i64)
    }

    /// Another number as soon as any of those keys, or what they sort into, is another.
    fn keys_of_places_stamp(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut stamp = DefaultHasher::new();
        for i in 0..blaze_app_core::quick_sort::DEFAULT_BOUND_SLOTS {
            self.quick_sort_slot_chord(i).hash(&mut stamp);
            self.quick_sort_slot_folder(i).hash(&mut stamp);
            self.quick_sort_slot_label(i).hash(&mut stamp);
            self.album_slot_title(i).hash(&mut stamp);
            self.core.settings.album_slots.get(i).hash(&mut stamp);
        }
        stamp.finish()
    }

    /// Give it that key, or with -1 none.
    fn set_key_of_place(&mut self, place: &str, is_album: bool, slot: i64) {
        let slot = usize::try_from(slot).ok();
        if !is_album {
            self.core.now = Instant::now();
            let folder = std::path::Path::new(place);
            return self.core.set_folder_key(folder, slot);
        }
        let mut s = self.core.settings.clone();
        match slot {
            Some(slot) => s.give_album_key(slot, place),
            None => s.album_slots.iter_mut().for_each(|a| {
                if a == place {
                    a.clear();
                }
            }),
        }
        if s != self.core.settings {
            self.push_settings(s);
        }
    }

    /// The file behind a video or a Live Photo's film when a folder plays the photo library, "" for a
    /// real one. Only test builds have such a folder.
    fn pretend_film(&self, id: &str, motion: bool) -> String {
        #[cfg(any(debug_assertions, feature = "pretend-library"))]
        if crate::pretend_library::PretendLibrary::from_env().is_some() {
            return crate::pretend_library::film(id, motion);
        }
        let _ = (id, motion);
        String::new()
    }

    /// The host's function to wake its frame pump, callable from any thread. As a number: the
    /// bridge has no type for it.
    fn set_waker(&mut self, call: usize) {
        self.waker.set(call);
    }

    /// Someone chose Open Photos Library. Returns the dialog to show when it can't be opened.
    fn open_photos_library(&mut self) -> Option<&'static str> {
        use crate::photos::Next;
        #[cfg(any(debug_assertions, feature = "pretend-library"))]
        if let Some(pretend) = crate::pretend_library::PretendLibrary::from_env() {
            self.show_library(std::sync::Arc::new(pretend));
            return None;
        }
        match self
            .photos_question
            .start(&self.waker, self.core.bg.latest())
        {
            Next::Open => self.show_photos_library(),
            Next::Wait => {}
            Next::Explain(dialog) => return Some(dialog),
        }
        None
    }

    fn show_photos_library(&mut self) {
        if let Some(library) = blaze_photos::PhotosLibrary::open() {
            self.show_library(std::sync::Arc::new(library));
        }
    }

    fn show_library(
        &mut self,
        library: std::sync::Arc<dyn blaze_app_core::library_view::PhotoLibrary>,
    ) {
        self.core.now = Instant::now();
        let waker = self.waker.clone();
        let wake = std::sync::Arc::new(move || waker.wake());
        let options = blaze_app_core::library_view::LibraryOptions {
            downloads: self.core.settings.library_downloads,
            ..Default::default()
        };
        self.core.open_library(library, options, wake);
    }

    /// The answer to the system's question.
    fn poll_photos_question(&mut self) {
        match self.photos_question.poll(self.core.bg.latest()) {
            None => {}
            Some(blaze_photos::Access::Allowed) => self.show_photos_library(),
            Some(_) => self
                .core
                .show_toast("Blaze can't show your photos without your permission. Open the library again to change that."),
        }
    }

    /// Snapshot the active tree's rows — call on a `PanelsChanged` marker before reading.
    fn tree_refresh(&mut self) {
        let mut rows: Vec<TreeRowFfi> = Vec::new();
        if self.core.library_open() {
            for r in self.core.album_rows() {
                rows.push(TreeRowFfi {
                    name: r.title,
                    depth: r.depth as u32,
                    is_current: r.current,
                    count: r.count.map_or(-1, |c| c as i64),
                    has_children: r.expanded.is_some(),
                    expanded: r.expanded == Some(true),
                    loading: false,
                    is_up: false,
                    has_target: true,
                    is_archive: false,
                    path: std::path::PathBuf::new(),
                    album: Some(r.id),
                });
            }
        } else if self.core.tree_is_fs() {
            // A leading "up to <parent>" row (climbs a level on click), when not at the
            // filesystem root — the in-list affordance replacing a header button. It sits
            // at depth 0 (a level *above* the root), so the root + its subtree shift one
            // indent right, reflecting the hierarchy.
            let above = self.core.fs_tree_parent_name();
            self.tree_snapshot = TreeRows::Folders(above, self.core.fs_tree_rows());
            return;
        } else if let Some(p) = self.core.folder_tree_panel.as_ref() {
            for (i, row) in p.rows.iter().enumerate() {
                rows.push(TreeRowFfi {
                    name: row.name.clone(),
                    depth: row.depth,
                    is_current: row.current,
                    count: row.count.map(|c| c as i64).unwrap_or(-1),
                    has_children: false,
                    expanded: false,
                    loading: false,
                    is_up: row.up,
                    has_target: p.targets.get(i).map(|t| t.is_some()).unwrap_or(false),
                    is_archive: false,
                    path: std::path::PathBuf::new(),
                    album: None,
                });
            }
        }
        self.tree_snapshot = TreeRows::Listed(rows);
    }

    fn tree_row_count(&self) -> usize {
        self.tree_snapshot.len()
    }

    /// Another number when a new [`tree_refresh`](Self::tree_refresh) would bring other rows. 0: nobody knows.
    fn tree_version(&self) -> u64 {
        match self.core.tree_is_fs() && !self.core.library_open() {
            true => self.core.fs_tree_version(),
            false => 0,
        }
    }

    /// The row of the folder or album on screen, or -1. The tree's rows can be a tick behind what's on screen, and then the
    /// folder that was there before isn't the one to scroll to.
    fn tree_current_row(&self) -> i64 {
        let Some(at) = self.tree_snapshot.current() else {
            return -1;
        };
        let row = self.tree_snapshot.get(at).filter(|r| r.album.is_none());
        let here = self.core.current_folder_abs();
        let other = |r: std::borrow::Cow<'_, TreeRowFfi>| {
            self.core.tree_is_fs() && here.as_deref() != Some(r.path.as_path())
        };
        match row.is_some_and(other) {
            true => -1,
            false => at as i64,
        }
    }

    /// A row's indent depth in the hierarchy (0 = root).
    fn tree_row_depth(&self, i: usize) -> u32 {
        self.tree_snapshot.get(i).map(|r| r.depth).unwrap_or(0)
    }

    fn tree_row_name(&self, i: usize) -> String {
        self.tree_snapshot
            .get(i)
            .map(|r| r.name.clone())
            .unwrap_or_default()
    }

    /// The current folder ("you are here") — highlighted.
    fn tree_row_is_current(&self, i: usize) -> bool {
        self.tree_snapshot
            .get(i)
            .map(|r| r.is_current)
            .unwrap_or(false)
    }

    /// The v1 "up to parent" affordance row (archive tree only).
    fn tree_row_is_up(&self, i: usize) -> bool {
        self.tree_snapshot.get(i).map(|r| r.is_up).unwrap_or(false)
    }

    /// Worth a disclosure chevron (Finder tree: has or may have subfolders).
    fn tree_row_has_children(&self, i: usize) -> bool {
        self.tree_snapshot
            .get(i)
            .map(|r| r.has_children)
            .unwrap_or(false)
    }

    /// An archive leaf row (task #108) — the host draws a zipper icon instead of a folder.
    fn tree_row_is_archive(&self, i: usize) -> bool {
        self.tree_snapshot
            .get(i)
            .map(|r| r.is_archive)
            .unwrap_or(false)
    }

    /// Expanded right now (Finder tree).
    fn tree_row_expanded(&self, i: usize) -> bool {
        self.tree_snapshot
            .get(i)
            .map(|r| r.expanded)
            .unwrap_or(false)
    }

    /// Expanded but its children are still being read (show a spinner).
    fn tree_row_loading(&self, i: usize) -> bool {
        self.tree_snapshot
            .get(i)
            .map(|r| r.loading)
            .unwrap_or(false)
    }

    /// The photo-count badge, or -1 when the row has none.
    fn tree_row_count_badge(&self, i: usize) -> i64 {
        self.tree_snapshot.get(i).map(|r| r.count).unwrap_or(-1)
    }

    /// Whether the row is clickable / openable.
    fn tree_row_has_target(&self, i: usize) -> bool {
        self.tree_snapshot
            .get(i)
            .map(|r| r.has_target)
            .unwrap_or(false)
    }

    // --- Thumbnails strip (task #83) ---

    /// Whether the Thumbnails tab is the visible left-pane content.
    fn thumbs_visible(&self) -> bool {
        self.core.thumbs_visible()
    }

    /// The left pane's active tab: 0 = Folders, 1 = Thumbnails (the tab-bar highlight).
    fn left_tab(&self) -> u8 {
        match self.core.left_tab {
            blaze_app_core::LeftTab::Folders => 0,
            blaze_app_core::LeftTab::Thumbnails => 1,
            blaze_app_core::LeftTab::Contents => 2,
        }
    }

    /// Deck length — the strip's virtual row count.
    fn thumb_count(&self) -> usize {
        self.core.source.len()
    }

    /// The current photo's playlist index (the highlight), or -1 on an empty deck.
    fn thumb_current(&self) -> i64 {
        self.core.playlist.current().map(|i| i as i64).unwrap_or(-1)
    }

    /// The thumb store's change counter — cheap "anything new?" probe per pull.
    fn thumb_dirty(&self) -> u64 {
        self.core.thumbs.cache.dirty() + self.core.burst_news()
    }

    /// The entry's generation (0 = no thumb yet). Swift skips re-pulling pixels
    /// for a cell whose generation it already holds (pull-once, plan §8).
    fn thumb_gen(&self, i: usize) -> u64 {
        self.core.thumbs.cache.get(i).map(|e| e.gen).unwrap_or(0)
    }

    fn thumb_width(&self, i: usize) -> u32 {
        self.core.thumbs.cache.get(i).map(|e| e.w).unwrap_or(0)
    }

    fn thumb_height(&self, i: usize) -> u32 {
        self.core.thumbs.cache.get(i).map(|e| e.h).unwrap_or(0)
    }

    /// One entry's RGBA8 pixels, copied once on demand for exactly this cell
    /// (never a bulk clone of the store — plan §8).
    fn thumb_rgba(&self, i: usize) -> Vec<u8> {
        self.core
            .thumbs
            .cache
            .get(i)
            .map(|e| e.payload.rgba.clone())
            .unwrap_or_default()
    }

    /// The cell's display filename (the basename of the item's name/path).
    fn thumb_name(&self, i: usize) -> String {
        self.core.thumbnail_name(i)
    }

    /// What to show when that's too wide. Empty = shorten it in the middle.
    fn thumb_day(&self, i: usize) -> String {
        self.core.thumbnail_day(i).unwrap_or_default()
    }

    /// Whether the cell is an archive **door** — typed off the path, no I/O (task #105).
    ///
    /// A door has no thumbnail to decode: its frame is a 1×1 transparent sentinel, so a
    /// cell that went through the normal pixel path above would come out blank. The host
    /// draws the door artwork here instead, from the same one-time asset the card uses.
    /// It never touches the archive — the strip has no more right to decompress one than
    /// the prefetch ring does.
    /// Whether the cell is a text file, which has its system's icon, or a book without its cover.
    fn thumb_text(&self, i: usize) -> bool {
        self.core.thumb_is_an_icon(i)
    }

    fn thumb_archive(&self, i: usize) -> bool {
        self.core.item_archive_kind(i).is_some()
    }

    /// Item-type badge: 0 none, 1 video, 2 Live Photo, 3 animated, 4 audio. Live/animated
    /// appear once their (lazily filled) caches know; video is always known.
    ///
    /// A door gets none: the folder artwork it draws already says what it is, which is
    /// exactly the split the egui strip makes.
    fn thumb_badge(&self, i: usize) -> u8 {
        if matches!(
            blaze_app_core::video::item_kind(self.core.source.as_ref(), i),
            blaze_app_core::LibraryItemKind::Video(_)
        ) {
            return 1;
        }
        if self.core.item_is_audio(i) {
            return 4;
        }
        if matches!(self.core.live_motion_cache.get(&i), Some(Some(_))) {
            return 2;
        }
        if self
            .core
            .meta_cache
            .get(&i)
            .is_some_and(|m| m.animated.is_some())
        {
            return 3;
        }
        0
    }

    /// How many photos a burst has, for the one that's shown for it. 0 = it isn't one.
    fn thumb_burst(&self, i: usize) -> usize {
        self.core.burst_size(i).unwrap_or_default()
    }

    /// The item's session rotation override in clockwise quarter turns (0..=3) —
    /// applied at draw so the strip matches the viewer (fixed cells: no reflow).
    fn thumb_rotation(&self, i: usize) -> u8 {
        match self.core.rotations.get(&i) {
            Some(blaze_render::Rotation::R90) => 1,
            Some(blaze_render::Rotation::R180) => 2,
            Some(blaze_render::Rotation::R270) => 3,
            _ => 0,
        }
    }

    /// Whether the item's decode failed (broken-image glyph, never a spinner).
    fn thumb_failed(&self, i: usize) -> bool {
        self.core.failed.contains(&i) || self.core.thumbs.failed.contains(&i)
    }

    /// Its file is only in the cloud, and a small picture isn't worth a download.
    fn thumb_away(&self, i: usize) -> bool {
        self.core.thumbs.away.contains(&i)
    }

    /// The Selected view's photos, in order (task #259). Empty when the strip shows all: then
    /// cell `i` is photo `i`. Everything else about a cell is asked for by photo.
    fn thumb_items(&self) -> Vec<usize> {
        if !self.core.selection.only {
            return Vec::new();
        }
        self.core.selection.items().to_vec()
    }

    /// Another number whenever a photo was selected or taken out.
    fn selection_changes(&self) -> u64 {
        self.core.selection.changes()
    }

    fn selection_count(&self) -> usize {
        self.core.checked_count()
    }

    fn selection_count_in_panel(&self) -> usize {
        self.core.selection.len()
    }

    fn checked_elsewhere_words(&self) -> String {
        self.core.checked_elsewhere_words()
    }

    fn selection_only(&self) -> bool {
        self.core.selection.only
    }

    /// "4 photos", "1 video", "3 items".
    fn selection_words(&self) -> String {
        self.core.selection_words()
    }

    fn selection_has_files(&self) -> bool {
        self.core.can_act_on_selected()
    }

    fn point_at_count(&mut self, on: bool) {
        self.core.now = Instant::now();
        self.core.point_at_count(on);
    }

    fn kind_here(&self) -> String {
        self.core.kind_here().to_string()
    }

    /// The small count in the corner is there.
    fn selection_count_shown(&self) -> bool {
        self.core.selection_count_here().is_some()
    }

    /// The photo on screen is selected.
    fn selected_here(&self) -> bool {
        self.core.selected_here()
    }

    fn thumb_selected(&self, i: usize) -> bool {
        self.core.is_selected(i)
    }

    /// A click on the photo's circle; `through` with Shift, for everything since the last one.
    fn thumb_select(&mut self, i: usize, through: bool) {
        self.core.now = Instant::now();
        self.core.click_selected(i, through);
    }

    /// The strip's All | Selected.
    fn show_only_selected(&mut self, only: bool) {
        self.core.now = Instant::now();
        self.core.show_only_selected(only);
    }

    /// Move or copy everything that's selected to Quick Sort slot `slot` (from 0).
    fn sort_selected(&mut self, slot: u8) {
        self.core.now = Instant::now();
        self.core.sort_selected(slot);
    }

    /// A strip cell click: absolute jump + the instant thumb-preview present.
    fn thumb_click(&mut self, i: usize) {
        self.core.now = Instant::now();
        self.core.thumb_jump(i);
    }

    /// The shell's visible + overscan cell ranges (inclusive playlist indices) —
    /// the demand window fills and eviction protect. Reported on scroll.
    fn thumbs_set_viewport(
        &mut self,
        vis_lo: usize,
        vis_hi: usize,
        over_lo: usize,
        over_hi: usize,
    ) {
        self.core
            .strip_in_view((vis_lo, vis_hi), (over_lo, over_hi));
    }

    /// The user grabbed the list (not our own animation): detach auto-follow.
    fn thumbs_user_scrolled(&mut self) {
        self.core.thumbs.follow.user_scrolled();
    }

    /// The pending follow-scroll command's target (-1 = none) + generation.
    /// Swift reads both, starts the scroll, calls `take_thumb_scroll`, and
    /// reports `thumbs_scroll_done(gen)` when the animation lands.
    fn thumb_scroll_item(&self) -> i64 {
        let to = self.core.strip_scroll();
        to.and_then(|(cell, _)| self.core.strip_item(cell))
            .map_or(-1, |item| item as i64)
    }

    fn thumb_scroll_gen(&self) -> u64 {
        self.core.thumbs.pending_scroll.map(|c| c.gen).unwrap_or(0)
    }

    fn take_thumb_scroll(&mut self) {
        self.core.thumbs.pending_scroll = None;
    }

    fn thumbs_scroll_done(&mut self, gen: u64) {
        self.core.thumbs.follow.programmatic_done(gen);
    }

    /// The current photo's folder path — the host keys "scroll the current row into view"
    /// off changes to this, so it fires only when the folder actually changes (not on an
    /// unrelated expand/collapse). Empty when nothing is loaded.
    fn tree_current_path(&self) -> String {
        if self.core.library_open() {
            let rows = self.core.album_rows();
            let here = rows.into_iter().find(|r| r.current);
            return here.map_or(String::new(), |r| format!("{:?}", r.id));
        }
        self.core
            .current_folder_abs()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Activate a row (a name click): the "up" row climbs a level; a Finder folder opens
    /// (loads its photos); a v1 archive row re-scopes/opens.
    fn tree_activate(&mut self, i: usize) {
        self.core.now = Instant::now();
        let Some(row) = self.tree_snapshot.get(i).map(|r| r.into_owned()) else {
            return;
        };
        if let Some(album) = row.album {
            if album.holds_photos() {
                self.core.click_collection(album);
            } else {
                self.core.library_toggle(&album);
            }
        } else if self.core.tree_is_fs() {
            if row.is_up {
                self.core.fs_tree_extend_up();
            } else {
                self.core.fs_tree_open(row.path);
            }
        } else {
            self.core.tree_activate(i);
        }
    }

    fn breadcrumb_archive(&self) -> String {
        self.core
            .breadcrumb_archive()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Folder, archive or document path in Thumbnails.
    fn breadcrumb_path(&self) -> String {
        self.core
            .breadcrumb_path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn open_tree_folder(&mut self, path: &str) {
        self.core.now = Instant::now();
        self.core.open_breadcrumb(path.into());
    }

    /// Toggle a row's expansion (the chevron) — Finder tree only; browsing, no load.
    fn tree_toggle(&mut self, i: usize) {
        self.core.now = Instant::now();
        if let Some(album) = self.tree_snapshot.album(i) {
            self.core.library_toggle(&album);
        } else if self.core.tree_is_fs() {
            if let Some(row) = self.tree_snapshot.get(i) {
                let path = row.path.clone();
                self.core.fs_tree_toggle(&path);
            }
        }
    }

    /// A native menu item fired, by stable [`Action`] id (`"open_file"`, `"rotate_cw"`, …)
    /// — the same dispatch path as the keyboard. Unknown ids are ignored.
    fn menu_action(&mut self, id: &str) {
        self.core.now = Instant::now();
        match id {
            // Only for photo libraries, and those are only on the Mac.
            "next_month" => self.core.step_month(true),
            "prev_month" => self.core.step_month(false),
            _ => {
                if let Some(action) = Action::from_id(id) {
                    self.core.handle(CoreEvent::MenuAction(action));
                }
            }
        }
    }

    /// A button beside the photo that says what it does, such as Uncheck All in the corner. It does that wherever the keys are. A menu's command can mean something else for Browse's list: there,
    /// Uncheck All is the key that leaves no row selected, and the X in the corner did nothing (the owner, 2026-12-31). The panels of Windows and Linux call the same.
    fn panel_action(&mut self, id: &str) {
        self.core.now = Instant::now();
        // A button on the caption, and no command with a key of its own.
        if id == crate::tools::COPY_CAPTION {
            self.core.copy_caption();
        } else if Action::from_id(id) == Some(Action::CopyImageText) {
            // The Text tab's button copies what the tab shows. The menu's command takes all of a piece of scene art.
            self.core.copy_text_shown();
        } else if let Some(action) = Action::from_id(id) {
            self.core.dispatch_action(action);
        }
    }

    /// A toolbar nav/random button was pressed and **held** → begin hold-to-blaze for its
    /// action (task #55). The Swift host kicks the pump + drains afterward, exactly like a
    /// keypress, so the self-paced advance runs for as long as the button is held.
    fn begin_pointer_nav(&mut self, action_id: &str) {
        self.core.now = Instant::now();
        if let Some(action) = Action::from_id(action_id) {
            self.core.begin_pointer_nav(action);
        }
    }

    /// The held toolbar nav/random button was released → stop blazing.
    fn end_pointer_nav(&mut self) {
        self.core.end_pointer_nav();
    }

    /// Right-click over the photo: the core decides the context-menu item set from live
    /// state and answers with `ShowContextMenu` (task #41); the host pops the NSMenu.
    fn context_menu(&mut self) {
        self.core.now = Instant::now();
        self.core.show_context_menu();
    }

    /// Open a single file / folder / archive path — the `--pb-open` dev argument, or a
    /// one-item drop. See [`open_paths`](Self::open_paths).
    fn open_path(&mut self, path: &str) {
        self.open_paths(vec![path.to_string()]);
    }

    /// Parse the launch command line (task #78) and apply it: session-only overrides land
    /// on the core immediately (`AppCore::apply_launch_overrides` — safe pre-window; later
    /// reads like `startup_fullscreen` / `effective_appearance` consume them), and the
    /// positional paths are stashed for [`open_launch_paths`](Self::open_launch_paths).
    ///
    /// `argv` is the **full** `ProcessInfo.processInfo.arguments` — argv[0] included; clap
    /// consumes the first element as the program name (dropping it would eat the first real
    /// flag or path). `version` is the bundle's version string (`CFBundleShortVersionString`
    /// + build id — this crate's own `CARGO_PKG_VERSION` is meaningless here).
    ///
    /// A parse error is a no-op: [`cli_preflight`] already gated help/version/usage errors
    /// before the engine was built, so an `Err` here means the host skipped the preflight —
    /// the launch degrades to "no CLI", never a crash.
    fn apply_launch_args(&mut self, argv: Vec<String>, version: String) {
        let Ok(cli) = blaze_cli::parse_from(argv, &version) else {
            return;
        };
        self.core.apply_launch_overrides(&cli.to_overrides());
        // `--metrics`: swap in a recording StageTimes (the winit shell passes
        // `StageTimes::enabled()` into `App::new` the same way). The core records the
        // stages itself (decode/upload/render/present/drain); the host prints
        // [`metrics_report`](Self::metrics_report) on quit.
        if self.core.launch.metrics {
            self.core.metrics = blaze_app_core::metrics::StageTimes::enabled();
        }
        self.pending_launch_paths = cli
            .launch_paths()
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        // A permanent (never-consumed) copy for the host's double-delivery dedup: a
        // bare-path launch delivers the same path twice — parsed argv AND an AppKit
        // document-open Apple Event — and Swift drops the echo against this record.
        self.launch_paths_record = self.pending_launch_paths.clone();
    }

    /// How many positional launch paths the CLI carried — the never-consumed record
    /// behind [`launch_path_at`](Self::launch_path_at) (unlike the open stash, which
    /// `open_launch_paths` consumes). The host reads these to build its Apple-Event
    /// echo filter for bare-path launches.
    fn launch_path_count(&self) -> usize {
        self.launch_paths_record.len()
    }

    /// The `i`th recorded launch path ("" out of range) — see `launch_path_count`.
    fn launch_path_at(&self, i: usize) -> String {
        self.launch_paths_record.get(i).cloned().unwrap_or_default()
    }

    /// The `--metrics` end-of-run summary (task #78): the core's per-stage p50/p95/p99
    /// table, or "" when metrics are off / nothing was recorded. The host prints it to
    /// stdout on quit — the winit shell's post-`run_app` report, minus that shell's
    /// pool-thread extras (its `POOL_DECODE_MS` is winit-local plumbing; the core's
    /// `decode` row covers the same stage here).
    fn metrics_report(&self) -> String {
        self.core.metrics.report()
    }

    /// The system wants the app to close: the Dock, a closed window or a logout, none of which
    /// go through the core. `false` while files are still being sorted or exported. The host then
    /// waits for [`poll_exit`](Self::poll_exit) and asks again.
    fn prepare_to_quit(&mut self) -> bool {
        self.core.now = Instant::now();
        if !self.core.may_quit() {
            return false;
        }
        self.core.clear_archive_passwords();
        self.core
            .finish_file_work_for_exit(std::time::Duration::from_secs(4));
        true
    }

    /// Whether Blaze looks for updates by itself. What it has downloaded is updated under the same setting (task #308).
    fn may_look_for_updates(&mut self, may: bool) {
        self.core.components.may_look_for_updates(may);
    }

    /// A video is playing, so the screen should stay on.
    fn wants_display_awake(&self) -> bool {
        self.core.wants_display_awake()
    }

    /// While the host waits to close: 0 quit now, 1 keep waiting, 2 stay open after all.
    fn poll_exit(&mut self) -> u8 {
        use blaze_app_core::app_core::QuitWait;
        self.core.now = Instant::now();
        match self.core.poll_exit() {
            QuitWait::No => 0,
            QuitWait::Yes => 1,
            QuitWait::CalledOff => 2,
        }
    }

    /// Open the paths stashed by [`apply_launch_args`](Self::apply_launch_args) — called by
    /// the host once the canvas exists (the winit shell defers its launch open into
    /// `resumed()` the same way). Consumed exactly once: a second call returns `false` and
    /// opens nothing (the idempotence guard the double-delivery arbitration leans on).
    ///
    /// A launch honors `--recursive` / `--no-recursive`. Without one, a folder follows the saved
    /// preference and a file opens just its own folder.
    fn open_launch_paths(&mut self) -> bool {
        if self.pending_launch_paths.is_empty() {
            return false;
        }
        let paths = std::mem::take(&mut self.pending_launch_paths);
        self.open_paths_inner(paths, self.core.launch.recursive);
        true
    }

    /// Open launch/drop/panel paths (ADR-019):
    /// a lone directory follows the subfolder setting, a lone `.zip`/`.7z` opens to its contents, files
    /// scan/list per the launch policy (a single file → its folder flat, cursor on it). Routed
    /// through the core's `open_plan`, whose `Begin*` effects this crate executes on its
    /// worker threads. Empty / all-empty input is ignored (never blanks the current photo).
    fn open_paths(&mut self, paths: Vec<String>) {
        self.open_paths_inner(paths, None);
    }

    /// The NSSavePanel for an export closed (task #89): `path` is the chosen file, or ""
    /// when the user cancelled. Stale ids are ignored by the core.
    fn save_panel_resolved(&mut self, request_id: u64, path: String) {
        let path = (!path.is_empty()).then(|| std::path::PathBuf::from(path));
        self.core.save_panel_resolved(request_id, path);
    }

    /// The shared open body. `typed` is the launch's `--recursive` / `--no-recursive`, and `None`
    /// for anything opened later.
    fn open_paths_inner(&mut self, paths: Vec<String>, typed: Option<bool>) {
        self.core.now = Instant::now();
        let paths = paths.into_iter().map(PathBuf::from).collect();
        self.core.open_paths(paths, typed);
    }

    /// Restart the idle interval after AppKit returns control to the viewer.
    fn pointer_activity(&mut self) {
        self.core.pointer_activity();
    }

    /// The pointer moved (physical px, top-left origin — the winit `CursorMoved` convention;
    /// the Swift view flips AppKit's bottom-left origin and scales by the backing factor).
    /// Anchors pinch/wheel zoom, drives drag-to-pan while the left button is down, and
    /// un-hides the cursor.
    fn pointer_moved(&mut self, x: f32, y: f32) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::PointerMoved { x, y });
    }

    /// The modifier keys held with a pointer or scroll event, the winit shell's
    /// `ModifiersChanged` mirrored. A key press already carries its own, but a drag or swipe
    /// needs the live state: Shift turns a drag over a 3D model into a slide.
    fn modifiers_changed(&mut self, ctrl: bool, shift: bool, alt: bool, logo: bool) {
        self.core.mods = Modifiers {
            ctrl,
            shift,
            alt,
            logo,
        };
    }

    /// Left mouse button pressed/released — the winit shell's `MouseInput(Left)` arm
    /// mirrored: a press on a folder-tree row fires that control (the open-panel / play-hint /
    /// scan-pill affordances are native SwiftUI views and handle their own clicks); anywhere
    /// else it toggles drag-to-pan.
    fn mouse_left(&mut self, pressed: bool) {
        self.core.now = Instant::now();
        if pressed && self.core.folder_tree_click() {
            // A folder-tree row opened a folder / a "… n more" marker paged; the
            // open plan's Begin* effects drain below like any other press.
        } else {
            // Down grabs; up may throw a 3D model (the core decides).
            self.core.set_dragging(pressed);
        }
    }

    /// Line-precise scroll (a mouse wheel notch) — pan or zoom per the Scroll-wheel setting.
    fn scroll_lines(&mut self, x: f32, y: f32) {
        self.core.now = Instant::now();
        self.core
            .handle(CoreEvent::Scroll(contract::ScrollDelta::Lines { x, y }));
    }

    /// Pixel-precise scroll (a trackpad two-finger swipe), in **physical px** (the winit
    /// convention — the Swift view scales AppKit's points by the backing factor).
    fn scroll_pixels(&mut self, x: f32, y: f32) {
        self.core.now = Instant::now();
        self.core
            .handle(CoreEvent::Scroll(contract::ScrollDelta::Pixels { x, y }));
    }

    /// Two fingers came down on the trackpad (0), left it (1), or what they moved has stopped gliding (2).
    fn scroll_touch(&mut self, touch: u8) {
        self.core.now = Instant::now();
        let touch = match touch {
            0 => contract::Touch::Down,
            1 => contract::Touch::Lifted,
            _ => contract::Touch::Over,
        };
        self.core.handle(CoreEvent::Touch(touch));
    }

    /// Trackpad twist: `degrees` is the incremental rotation (`NSEvent.rotation`,
    /// counterclockwise positive). Rolls a 3D model; a photo ignores it.
    fn twist(&mut self, degrees: f32) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::Twist { degrees });
    }

    /// Trackpad pinch: `delta` is the incremental magnification (`NSEvent.magnification`,
    /// + spread to zoom in, − pinch to zoom out) — zooms about the cursor.
    fn pinch(&mut self, delta: f32) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::Pinch { delta });
    }

    /// Trackpad two-finger double-tap ("smart magnify"): toggle 100% ↔ fit, sharing the
    /// keyboard's `0` toggle so they can't drift.
    fn double_tap(&mut self) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DoubleTap);
    }

    /// Whether engine work is still outstanding (prefetch/decode/scan/archive in flight) —
    /// the host keeps the display link running while true, pauses when idle (the frame
    /// pump's continuous-vs-on-demand decision, NS1 item 7).
    fn work_pending(&self) -> bool {
        self.core.work_pending()
    }

    /// The photo library's album on screen, or "" outside of one.
    fn album_title(&self) -> String {
        self.core.album_title().unwrap_or_default()
    }

    /// The archive that's open, or "" outside of one.
    fn archive_title(&self) -> String {
        self.core.archive_title().unwrap_or_default()
    }

    /// The displayed photo's on-disk path ("" for an archive entry or the empty deck) —
    /// the host's title-bar **proxy icon** source (`NSWindow.representedURL`, macOS port
    /// task #12). Pulled on each `SetTitle` (that effect fires exactly when the displayed
    /// item changes, so the refresh stays off the hold-to-blaze hot path). RAM-only, never
    /// `noteNewRecentDocumentURL:` (no Recents → privacy #2 holds).
    fn current_photo_path(&self) -> String {
        self.core
            .displayed_item
            .and_then(|i| self.core.source.path(i))
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Where the motion of the Live Photo on screen is, in seconds, for a sound that took a while to open.
    fn live_sound_at(&self) -> f64 {
        self.core.live_sound().0
    }

    /// Whether that motion runs, and isn't paused.
    fn live_sound_runs(&self) -> bool {
        self.core.live_sound().1
    }

    /// Whether that file is on another drive or a share, which may take its time to answer, or never do.
    fn current_photo_is_elsewhere(&self) -> bool {
        use blaze_app_core::readers::Place;
        let item = self.core.displayed_item;
        item.is_some_and(|i| Place::of_item(&self.core.source, i) != Place::Here)
    }

    /// Whether it's on a share, where a question can take a trip again a moment after it was
    /// answered. The title bar gets its icon for such a file only under the pointer (task #345).
    fn current_photo_is_on_a_share(&self) -> bool {
        use blaze_app_core::readers::Place;
        let item = self.core.displayed_item;
        item.is_some_and(|i| Place::item_is_on_a_share(&self.core.source, i))
    }

    /// Whether a key or a toolbar button is held to go from photo to photo. Whoever does hasn't
    /// stayed on one, however slowly it goes.
    fn nav_is_held(&self) -> bool {
        self.core.held_nav().is_some()
    }

    /// Show a HUD toast — the host's feedback line after it executes a platform op
    /// (clipboard written, etc.), mirroring the winit shell's post-write toasts.
    fn toast(&mut self, msg: &str) {
        self.core.show_toast(msg);
    }

    // ---- The WriteClipboard payload accessors (see `pending_clipboard`). The host, on
    // the `WriteClipboard` marker: try `take_clipboard_text()` first; if empty, read the
    // image dimensions/file and `take_clipboard_image()`.

    /// The pending text payload's custom toast ("" = none; the host derives its
    /// default). Read BEFORE `take_clipboard_text` — taking the payload consumes
    /// both. Set by the recognized-text copy (task #45, "Copied 214 characters" /
    /// "Copied text + 1 QR code"); the Swift host adopts it when the mac backend
    /// lands (until then its generic toast stands).
    fn clipboard_text_toast(&self) -> String {
        match &self.pending_clipboard {
            Some(contract::ClipboardPayload::Text { toast: Some(t), .. }) => t.clone(),
            Some(contract::ClipboardPayload::Files { toast, .. }) => toast.clone(),
            _ => String::new(),
        }
    }

    /// The pending text payload ("" if none / it's an image). Consumes it.
    fn take_clipboard_text(&mut self) -> String {
        match self.pending_clipboard.take() {
            Some(contract::ClipboardPayload::Text { text, .. }) => text,
            other => {
                self.pending_clipboard = other; // put a non-text payload back
                String::new()
            }
        }
    }

    /// Files and folders to copy, or none. What there is to say about them afterwards is [`Self::clipboard_text_toast`], read before.
    fn take_clipboard_files(&mut self) -> Vec<String> {
        match self.pending_clipboard.take() {
            Some(contract::ClipboardPayload::Files { files, .. }) => {
                let text = files.iter().map(|f| f.to_string_lossy().into_owned());
                text.collect()
            }
            other => {
                self.pending_clipboard = other;
                Vec::new()
            }
        }
    }

    /// Pending image width in px (0 = no image payload).
    fn clipboard_image_width(&self) -> u32 {
        match &self.pending_clipboard {
            Some(contract::ClipboardPayload::Image { w, .. }) => *w,
            _ => 0,
        }
    }

    /// Pending image height in px (0 = no image payload).
    fn clipboard_image_height(&self) -> u32 {
        match &self.pending_clipboard {
            Some(contract::ClipboardPayload::Image { h, .. }) => *h,
            _ => 0,
        }
    }

    /// Sanitized RGB ICC bytes, or empty for sRGB.
    fn clipboard_image_profile(&self) -> Vec<u8> {
        match &self.pending_clipboard {
            Some(contract::ClipboardPayload::Image { icc: Some(icc), .. }) => icc.clone(),
            _ => Vec::new(),
        }
    }

    /// The on-disk file to offer alongside the pixels ("" for an archive entry).
    fn clipboard_image_file(&self) -> String {
        match &self.pending_clipboard {
            Some(contract::ClipboardPayload::Image { file: Some(p), .. }) => {
                p.to_string_lossy().into_owned()
            }
            _ => String::new(),
        }
    }

    /// What the system calls the format of the animation that goes along, or "" for none.
    fn clipboard_animation_type(&self) -> &'static str {
        use blaze_decode::AnimationKind::{Apng, Gif, Heif, LivePhoto, Webp};
        match &self.pending_clipboard {
            Some(contract::ClipboardPayload::Image {
                animation: Some((kind, _)),
                ..
            }) => match kind {
                Gif => "com.compuserve.gif",
                Apng => "public.png",
                Webp | Heif | LivePhoto => "", // nobody takes those
            },
            _ => "",
        }
    }

    /// And its file. Leaves the picture for [`Self::take_clipboard_image`].
    fn take_clipboard_animation(&mut self) -> Vec<u8> {
        match &mut self.pending_clipboard {
            Some(contract::ClipboardPayload::Image { animation, .. }) => {
                animation.take().map(|a| a.1).unwrap_or_default()
            }
            _ => Vec::new(),
        }
    }

    /// The pending image's RGBA8 pixels (`w*h*4`; empty if none). Consumes the payload.
    fn take_clipboard_image(&mut self) -> Vec<u8> {
        match self.pending_clipboard.take() {
            Some(contract::ClipboardPayload::Image { rgba, .. }) => rgba,
            other => {
                self.pending_clipboard = other;
                Vec::new()
            }
        }
    }

    /// The latest menu check/enabled state (pull after a `MenuStateChanged` marker).
    /// The live slideshow interval, formatted (`4s`, `0.5s`) — the macOS toolbar's
    /// slideshow control shows it (task #55). Read on each `syncToolbar`.
    fn slide_plays(&self) -> bool {
        self.core.slide_plays()
    }
    fn slideshow_interval_display(&self) -> String {
        self.core.slideshow_interval_display()
    }

    /// Spike (task #59): height (physical px) of the translucent glass toolbar the surface
    /// extends under, so the photo fits below it and zoom/fill overflow shows under the glass.
    /// `0` = classic opaque bar. Set on attach + resize by the glass-toolbar mode.
    fn set_content_top_inset(&mut self, px: u32) {
        self.core.set_content_top_inset(px);
    }

    /// Whether the current item has motion (dims the toolbar's Play-Animation button) and
    /// whether it's actively playing (lights it). Both read on each `syncToolbar` (task #55).
    fn current_has_motion(&mut self) -> bool {
        self.core.current_has_motion()
    }

    fn animation_playing(&self) -> bool {
        self.core.animation_playing()
    }

    /// The current theme-aware letterbox/background fill (sRGB), packed `0x00RRGGBB` — the
    /// same color photos letterbox with. The video presentation uses it so a letterboxed /
    /// Original video sits on the user's background, consistent with stills (task 79.9).
    fn other_card_seq(&self) -> u64 {
        self.core.other_card_seq()
    }

    fn effective_letterbox_rgb(&self) -> u32 {
        let [r, g, b] = self.core.effective_letterbox();
        (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
    }

    /// Any motion playing — animation/Live Photo OR a video (task 79.9). The toolbar
    /// Play/Pause glyph reads this so it reflects a playing video, not just an animation.
    fn motion_playing(&self) -> bool {
        self.core.motion_playing()
    }

    // ── Native video callbacks (task 79.9 phase 2): the shell's AVPlayer reports its
    //    authoritative state back so the core's passive proxy advances (making P /
    //    toolbar pause/resume/replay work + failures return to the poster). All
    //    session-gated inside the proxy.
    /// The active native-video session id (0 = none) — the host reconciles its AVPlayer
    /// against this each pump so a missed teardown can't leave a second video playing.
    fn native_video_session_id(&self) -> u64 {
        self.core.native_video_session_id()
    }
    fn native_video_opened(&mut self, session_id: u64, duration_ms: i64, has_audio: bool) {
        self.core
            .native_video_opened(session_id, duration_ms, has_audio);
    }
    fn native_video_state_changed(&mut self, session_id: u64, state: u8) {
        self.core.native_video_state_changed(session_id, state);
    }
    fn native_video_ended(&mut self, session_id: u64) {
        self.core.native_video_ended(session_id);
    }
    fn native_video_seek_completed(&mut self, session_id: u64, generation: u64, finished: bool) {
        self.core
            .native_video_seek_completed(session_id, generation, finished);
    }
    /// `recoverable` = the Swift shell's error classification (task #84 §8a):
    /// demux/codec-shaped failures are FFmpeg-fallback-eligible; missing-file /
    /// permission / DRM / network failures are not.
    fn native_video_failed(&mut self, session_id: u64, error: String, recoverable: bool) {
        self.core
            .native_video_failed(session_id, error, recoverable);
    }
    /// The native player's current position + duration (seconds), reported each pump
    /// so the core can remember a session-only resume position (task #94.2). Cheap;
    /// session-gated core-side. `duration <= 0` is ignored (not yet known).
    fn native_video_progress(&mut self, session_id: u64, position_secs: f64, duration_secs: f64) {
        self.core
            .native_video_progress(session_id, position_secs, duration_secs);
    }

    // ── Session-backed video (task #84 §8): the FFmpeg fallback renders through
    // the wgpu canvas and reports through these instead of the AVPlayer observer.

    /// Whether the displayed item plays through the cross-platform `VideoSession`
    /// (the FFmpeg route) — the host keys controls visibility + scrubber routing
    /// on this alongside its own `nativeVideo` checks.
    fn video_session_active(&self) -> bool {
        self.core.video_session_active() || self.core.audio_bar().is_some()
    }

    /// A Live Photo uses the session without taking movie controls or media keys.
    fn live_session_shown(&self) -> bool {
        self.core.live_session_shown()
    }

    /// Is a video actually on screen — on **either** backend? Unlike
    /// `video_session_active`, this is true for the Native routes (AVPlayer and the
    /// sample-buffer presenter) too, which is what MKV and WebM actually take.
    ///
    /// The Playback ▸ Subtitles flyout enables on this. Without it the flyout can't tell a
    /// still from an unprobed video, and would offer "Reading tracks…" over a photograph.
    fn video_showing(&self) -> bool {
        self.core.video_showing()
    }

    fn set_native_chapters(&mut self, id: u64, input: ChapterInput) {
        self.core.set_native_chapters(id, input.0);
    }

    fn context_guide(&self) -> u8 {
        self.core.context_guide().map_or(0, |g| g as u8)
    }

    fn disc_menu_id(&self) -> u64 {
        self.core.disc_menu_id()
    }
    fn disc_title_count(&self) -> usize {
        self.core.disc_title_count()
    }
    fn disc_episode_count(&self) -> usize {
        self.core.disc_episode_count()
    }
    fn disc_extras_start(&self) -> usize {
        self.core.disc_extras_start()
    }
    fn disc_title_label(&self, row: usize) -> String {
        self.core.disc_title_label(row)
    }
    fn current_disc_title(&self) -> i64 {
        self.core.current_disc_title().map_or(-1, |i| i as i64)
    }
    fn play_disc_title(&mut self, deck: u64, row: usize) {
        self.core.now = Instant::now();
        self.core.play_disc_title(deck, row)
    }

    fn chapter_menu_id(&self) -> u64 {
        self.core.chapter_menu_id()
    }

    fn chapters_loading(&self) -> bool {
        self.core.chapters_loading()
    }

    fn chapter_count(&self) -> usize {
        self.core.video_chapters().len()
    }
    fn chapter_menu_label(&self, row: usize) -> String {
        self.core.chapter_menu_label(row)
    }

    fn chapter_title(&self, row: usize) -> String {
        self.core
            .video_chapters()
            .get(row)
            .map(|m| m.title.clone())
            .unwrap_or_default()
    }
    fn chapter_seconds(&self, row: usize) -> f64 {
        self.core
            .video_chapters()
            .get(row)
            .map_or(0., |m| m.start.as_secs_f64())
    }
    fn chapter_at(&self, seconds: f64) -> i32 {
        std::time::Duration::try_from_secs_f64(seconds)
            .ok()
            .and_then(|t| blaze_decode::chapters::at(self.core.video_chapters(), t))
            .map_or(-1, |i| i as i32)
    }

    fn chapter_index(&self) -> i32 {
        self.core.current_chapter().map_or(-1, |i| i as i32)
    }
    fn can_step_chapter(&self, forward: bool) -> bool {
        self.core.chapter_destination(forward).is_some()
    }
    fn jump_chapter(&mut self, id: u64, row: usize) {
        self.core.now = Instant::now();
        self.core.jump_chapter(id, row);
    }

    fn set_movie_bar_bounds(&mut self, left: f32, right: f32, inset: f32) {
        self.core.movie_bar = (right > left).then_some(blaze_app_core::subtitle_engine::MovieBar {
            left,
            right,
            inset,
        });
    }

    fn movie_level(&self) -> u8 {
        self.core.movie_level()
    }
    fn movie_gain(&self) -> f32 {
        self.core.movie_gain()
    }
    fn set_movie_level(&mut self, level: u8) {
        self.core.now = Instant::now();
        self.core.set_movie_level(level);
    }
    fn playback_speed(&self) -> f32 {
        self.core.playback_speed()
    }
    fn set_playback_speed(&mut self, speed: f32) {
        self.core.now = Instant::now();
        self.core.set_playback_speed(speed);
    }

    fn video_controls_session_id(&self) -> u64 {
        let song = self.core.audio_bar().map(|a| a.session.0);
        song.unwrap_or_else(|| self.core.video_controls_session_id())
    }

    fn media_session_id(&self) -> u64 {
        self.core.media_session_id()
    }

    /// The session's playhead / duration in seconds (`0` = none/unknown) and
    /// whether it's actively playing — the SwiftUI scrubber's raw inputs, read
    /// each pump while a session is active (~display rate; cheap).
    fn video_session_elapsed_secs(&self) -> f64 {
        let song = self.core.audio_bar().map(|a| a.position.as_secs_f64());
        song.unwrap_or_else(|| self.core.video_session_elapsed_secs())
    }
    /// The place in the file that's playing, on its own clock (a disc's feature can be several).
    fn video_clip_secs(&self) -> f64 {
        let place = self.core.video_clip_position().unwrap_or_default();
        place.as_secs_f64()
    }
    fn video_session_duration_secs(&self) -> f64 {
        let song = self.core.audio_bar().map(|a| a.length.unwrap_or_default());
        song.map_or_else(
            || self.core.video_session_duration_secs(),
            |l| l.as_secs_f64(),
        )
    }
    fn video_shows_pause(&self) -> bool {
        let song = self.core.audio_bar().map(|a| a.shows_pause);
        song.unwrap_or_else(|| self.core.video_shows_pause())
    }
    fn video_session_playing(&self) -> bool {
        self.core.video_playing()
    }

    fn video_scrub_fraction(&mut self, frac: f32, preview: bool, held: bool) {
        self.core.video_scrub_fraction(frac, preview, held);
    }

    fn end_video_scrub(&mut self) {
        self.core.end_video_scrub();
    }

    // ── Session-video audio (task #84 §7, plan §7/1E): the FFmpeg audio decoder
    // that feeds the host's AVAudioEngine sink now lives behind an owned
    // usize-pointer handle (the free functions below), opened + driven on the
    // host's serial feeder queue — OFF the main actor (R5). Only the clock sample
    // still rides the core handle (main-actor, cheap).

    /// Host → core: one audio clock sample (the shell half of the clock bridge
    /// the winit shell implements in `video_audio.rs`). `state`: 0 Opening,
    /// 1 Playing, 2 Paused, 3 Buffering, 4 Ended, 5 Failed, 6 Absent.
    fn video_audio_clock(
        &mut self,
        session_id: u64,
        state: u8,
        position_secs: f64,
        latency_secs: f64,
        speed: f32,
    ) {
        use blaze_app_core::video::{AudioClockSample, AudioClockState, VideoSessionId};
        let state = match state {
            1 => AudioClockState::Playing,
            2 => AudioClockState::Paused,
            3 => AudioClockState::Buffering,
            4 => AudioClockState::Ended,
            5 => AudioClockState::Failed,
            6 => AudioClockState::Absent,
            _ => AudioClockState::Opening,
        };
        self.core.video_audio_clock(AudioClockSample {
            session_id: VideoSessionId(session_id),
            state,
            position: std::time::Duration::from_secs_f64(position_secs.max(0.0)),
            output_latency: std::time::Duration::try_from_secs_f64(latency_secs).ok(),
            sampled_at_monotonic: std::time::Duration::ZERO, // delivered immediately
            speed: Some(speed),
        });
    }

    fn menu_state(&self) -> ffi::MenuStateFfi {
        let s = &self.last_menu_state;
        ffi::MenuStateFfi {
            scale: match s.scale {
                contract::ScaleMode::Fit => 0,
                contract::ScaleMode::Fill => 1,
                contract::ScaleMode::Original => 2,
            },
            info_basic: s.info_basic,
            info_full: s.info_full,
            panels_hidden: s.panels_hidden,
            hide_panels_enabled: s.hide_panels_enabled,
            recursive: s.recursive,
            show_archives: s.show_archives,
            show_audio: s.show_audio,
            viewed: s.viewed.bits(),
            code_by_folder: s.code_by_folder,
            has_audio: blaze_app_core::audio::enabled(),
            play_folder: s.play_folder,
            fullscreen: s.fullscreen,
            slideshow: s.slideshow,
            mute_live_audio: s.mute_live_audio,
            subtitles: s.subtitles,
            compare_pin_enabled: s.compare_pin_enabled,
            compare_pinned_here: s.compare_pinned_here,
            compare_toggle_enabled: s.compare_toggle_enabled,
            save_rotation_enabled: s.save_rotation_enabled,
            export_enabled: s.export_enabled,
            reveal_last_export_enabled: s.reveal_last_export_enabled,
            reveal_enabled: s.reveal_enabled,
            go_to_page_enabled: s.go_to_page_enabled,
            file_actions_enabled: s.file_actions_enabled,
            cancel_scan_enabled: s.cancel_scan_enabled,
            undo_enabled: s.undo.is_some(),
            undo_label: s.undo.as_deref().unwrap_or("Undo").to_string(),
            trashed: s.trashed.clone().unwrap_or_default(),
            space_toggles_video: s.space_toggles_video,
            export_mode: s.export_mode,
            step_keys: s.step_keys.code(),
            selected_count: s.selection.count,
            selected_here: s.selection.here,
            selected_only: s.selection.only,
            selected_files: s.selection.files,
        }
    }

    // ---- Startup window state + geometry persistence (finalize item 2): the core owns
    // the debounced save (`geometry_save_at` → tick 4e flushes `settings.save()`); the
    // host captures/restores real frames, in winit's stored convention (PHYSICAL px,
    // top-left virtual-desktop origin — the same settings.toml the egui build writes).

    /// Resolve the startup window mode from settings (`StartupMode` + the remembered
    /// last mode) — call once right after attach. `true` = enter the borderless speed
    /// mode; the core's `windowed` mirror is set here WITHOUT re-saving settings (this
    /// restores state, unlike the F toggle which changes it). A `--windowed` /
    /// `--fullscreen` launch override wins over the saved preference (task #78 — the
    /// winit shell resolves `overrides.windowed` the same way, pre-window); requires
    /// `apply_launch_args` to have run first (it has: the host preflights before attach).
    fn startup_fullscreen(&mut self) -> bool {
        let fs = match self.core.launch.windowed {
            Some(windowed) => !windowed,
            None => self.core.settings.start_fullscreen(),
        };
        self.core.windowed = !fs;
        fs
    }

    /// The appearance the app should ACTUALLY wear right now — the saved preference
    /// unless a `--theme` launch override is live (task #78). Same 0 system / 1 light /
    /// 2 dark encoding as `SettingsFormFfi::appearance_mode`. The host's
    /// `applyAppearancePreference` reads THIS; `settings_form()` stays the raw saved
    /// value (it edits the preference, and must not show a session override as saved).
    fn effective_appearance(&self) -> u8 {
        match self.core.effective_appearance() {
            blaze_app_core::settings::AppearanceMode::System => 0,
            blaze_app_core::settings::AppearanceMode::Light => 1,
            blaze_app_core::settings::AppearanceMode::Dark => 2,
        }
    }

    /// The saved windowed geometry (`present == false` when none was ever saved).
    fn saved_geometry(&self) -> ffi::WindowGeometryFfi {
        match self.core.settings.window {
            Some(g) => ffi::WindowGeometryFfi {
                present: true,
                x: g.x,
                y: g.y,
                w: g.w,
                h: g.h,
            },
            None => ffi::WindowGeometryFfi {
                present: false,
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
        }
    }

    /// The host's Moved/Resized tracker — winit's `track_windowed_geometry` mirrored:
    /// refresh the remembered geometry and arm the debounced save (the core tick
    /// flushes it once the user stops; a drag isn't a write storm). No-op in
    /// fullscreen — that geometry is the monitor, not a user-chosen spot.
    fn note_window_geometry(&mut self, x: i32, y: i32, w: u32, h: u32) {
        if !self.core.windowed {
            return;
        }
        let g = blaze_app_core::settings::WindowGeometry { x, y, w, h };
        if self.core.settings.window != Some(g) {
            self.core.settings.window = Some(g);
            self.core.geometry_save_at =
                Some(Instant::now() + std::time::Duration::from_millis(500));
        }
    }

    // ---- The NS2 dialog seam: `ShowDialog`/`CloseDialog`/`SetDialogChecking` effects out
    // (with the text payload stashed — see `dialog_message`), `DialogResolved` results in.
    // Each entry point maps one user gesture in a native dialog to the shell-neutral
    // `contract::DialogResult` and lets `AppCore::handle_dialog_resolved` own the reaction
    // (close, cancel workers, run the delete, re-open the archive) — the same seam the
    // winit shell's `route_dialog_outcome` feeds.

    /// The text payload of the most recent `ShowDialog` (pull right after the marker).
    fn dialog_confirm_to_trash(&self) -> bool {
        self.confirm_to_trash
    }

    fn dialog_confirm_trashed(&self) -> bool {
        self.confirm_trashed
    }

    fn trashed_lines(&self) -> String {
        // A name on the Mac may have anything in it.
        let plain = |text: &str| text.replace(char::is_control, " ");
        let line = |l: blaze_app_core::trashed::Line| {
            let since = l.when.duration_since(std::time::UNIX_EPOCH);
            let when = since.unwrap_or_default().as_secs();
            let (name, folder) = (plain(&l.name), plain(&l.folder));
            format!("{name}\u{1f}{folder}\u{1f}{}\u{1f}{when}\u{1e}", l.size)
        };
        self.core.trashed.lines().into_iter().map(line).collect()
    }

    fn dialog_message(&self) -> String {
        self.dialog_message.clone()
    }

    /// The inline password-field error ("" = none) — set on a wrong-password retry.
    fn dialog_password_error(&self) -> String {
        self.password_error.clone()
    }

    /// Esc / the close button dismissed the current dialog (whatever kind is up). The core
    /// arms the esc-guard, cancels a matching in-flight op, and closes.
    fn dialog_dismissed(&mut self) {
        self.core.now = Instant::now();
        let kind = self.shown_dialog;
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::Dismissed(kind),
        ));
    }

    /// A Message (or any other single-button) dialog's OK.
    fn dialog_closed(&mut self) {
        self.core.now = Instant::now();
        self.core
            .handle(CoreEvent::DialogResolved(contract::DialogResult::Closed));
    }

    /// The delete Confirm dialog answered (`true` = Delete). The core runs the permanent
    /// delete on the armed `pending_confirm_delete` item.
    fn dialog_confirm_answered(&mut self, confirmed: bool) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::ConfirmAnswered(confirmed),
        ));
    }

    /// "Quit Blaze Viewer?" answered: quit, or leave full screen.
    fn dialog_quit_answered(&mut self, quit: bool, remember: bool) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::QuitAnswered { quit, remember },
        ));
    }

    /// The open photo library can be changed from here (task #258).
    fn library_can_change(&self) -> bool {
        self.core.library_can_change()
    }

    /// The album on screen is one someone made, so photos can be taken out of it.
    fn can_remove_from_album(&self) -> bool {
        self.core.in_an_album_that_can_change()
    }

    /// What a delete command does in this photo library (0 = Delete, 1 = Delete Immediately, 2 = Delete
    /// Selected). Empty = leave it out. In a folder they're all empty.
    fn library_delete_title(&self, which: usize) -> &'static str {
        let titles = self.core.delete_titles().unwrap_or_default();
        titles.get(which).copied().unwrap_or_default()
    }

    /// The way to the newest photo of the open album: 0 = this is it, 1 = up the list, 2 = down.
    fn newest_arrow(&self) -> u8 {
        self.core.newest_arrow()
    }

    /// The photo on screen is a favorite.
    fn is_favorite_here(&self) -> bool {
        let here = self.core.displayed_item;
        here.is_some_and(|i| self.core.is_favorite(i))
    }

    fn selected_are_favorites(&self) -> bool {
        self.core.selected_are_favorites()
    }

    /// The album a number key adds to, by name. Empty = none yet.
    fn album_slot_title(&self, slot: usize) -> String {
        let album = u8::try_from(slot)
            .ok()
            .and_then(|s| self.core.album_of_slot(s));
        album.map_or(String::new(), |a| self.core.album_name(&a))
    }

    /// Whether changing a photo library is offered at all: then Settings has a tab for its keys.
    fn library_changes_offered(&self) -> bool {
        #[cfg(any(debug_assertions, feature = "pretend-library"))]
        if crate::pretend_library::PretendLibrary::from_env().is_some() {
            return true;
        }
        #[cfg(target_os = "macos")]
        return blaze_photos::changes_offered();
        #[cfg(not(target_os = "macos"))]
        false
    }

    /// That number key has an album, also when its name can't be told because the library isn't open.
    fn album_slot_taken(&self, slot: usize) -> bool {
        let albums = &self.core.settings.album_slots;
        albums.get(slot).is_some_and(|album| !album.is_empty())
    }

    /// From Settings: the album of a number key, by its id. Empty = none.
    fn set_album_slot(&mut self, slot: usize, album: String) {
        let mut s = self.core.settings.clone();
        s.give_album_key(slot, &album);
        if s.album_slots != self.core.settings.album_slots {
            self.push_settings(s);
        }
    }

    /// A new empty album, which that key adds to from then on.
    fn new_album_for_key(&mut self, slot: usize, title: &str) {
        self.core.now = Instant::now();
        if let Ok(slot) = u8::try_from(slot) {
            self.core.new_album_for_key(slot, title);
        }
    }

    fn clear_album_slots(&mut self) {
        let mut s = self.core.settings.clone();
        s.album_slots.iter_mut().for_each(String::clear);
        if s.album_slots != self.core.settings.album_slots {
            self.push_settings(s);
        }
    }

    /// The list of albums to choose from: how many photos it's for, and the number key it's also for.
    fn choosing_count(&self) -> usize {
        self.core.choosing_for().0
    }
    fn choosing_key(&self) -> String {
        self.core.choosing_for().1
    }
    /// Reads the albums, for the getters below. Returns how many there are.
    fn read_album_choices(&mut self) -> usize {
        self.album_choices = self.core.album_choices();
        self.album_choices.len()
    }
    fn album_choice(&self, i: usize, what: u8) -> String {
        let Some(c) = self.album_choices.get(i) else {
            return String::new();
        };
        match what {
            0 => c.id.to_string(),
            1 => c.title.clone(),
            2 => c.inside.clone(),
            _ => c.key.clone(),
        }
    }
    fn album_chosen(&mut self, id: String) {
        self.choose(blaze_app_core::library_change::AlbumChosen::Album(
            id.into(),
        ));
    }
    fn new_album_named(&mut self, title: String) {
        self.choose(blaze_app_core::library_change::AlbumChosen::New(title));
    }
    fn choose(&mut self, chosen: blaze_app_core::library_change::AlbumChosen) {
        self.core.now = Instant::now();
        let answer = contract::DialogResult::AlbumChosen(chosen);
        self.core.handle(CoreEvent::DialogResolved(answer));
    }

    /// The question about losing the selection answered.
    fn dialog_lose_selection_answered(&mut self, quit: bool) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::LoseSelectionAnswered(quit),
        ));
    }

    /// Quitting would lose a selection, and the question about that is on its way: don't quit. Asked
    /// while there's a window, before [`prepare_to_quit`](Self::prepare_to_quit).
    fn asks_about_selection(&mut self) -> bool {
        self.core.now = Instant::now();
        self.core.asks_about_selection()
    }

    /// The clipboard refused the picture.
    fn copy_failed(&mut self) {
        self.core.copy_failed();
    }

    /// Whether there is still a copied photo to ask about.
    fn copy_question_stands(&self) -> bool {
        self.core.copy_question_stands()
    }

    /// The question after copying a photo answered.
    fn dialog_copy_answered(&mut self, with_file: bool, remember: bool) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::CopyAnswered {
                with_file,
                remember,
            },
        ));
    }

    /// A menu has opened, or the last one has closed.
    fn menu_is_open(&mut self, open: bool) {
        self.core.now = Instant::now();
        self.core.menu_is_open(open);
    }

    /// Whether the window is in its own (Spaces) full screen, where Esc may ask before it quits,
    /// and the shortcut that leaves it.
    fn set_native_fullscreen(&mut self, on: bool, shortcut: String) {
        self.core.native_fullscreen = on.then_some(shortcut);
    }

    /// The password prompt submitted an entry: the core shows "Checking…" and re-opens the
    /// pending archive with it (`BeginArchiveOpen` — intercepted onto this crate's worker).
    fn password_submitted(&mut self, password: String) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::PasswordSubmitted(Some(SecretString::new(password))),
        ));
    }

    fn pdf_page_count(&self) -> usize {
        self.core.pdf_page_count()
    }
    fn page_deck(&self) -> u64 {
        self.core.content_gen
    }
    fn submit_page(&mut self, deck: u64, page: usize) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::PageChosen { deck, page },
        ));
    }

    /// What a date someone is typing means (task #267). Empty = not a date.
    fn date_meant(&self, text: &str) -> String {
        let when = self.core.date_typed(text, unix_now());
        when.map_or_else(String::new, |w| w.text)
    }
    /// The years there are photos from.
    fn dates_here(&self) -> String {
        self.core.dates_here()
    }
    fn submit_date(&mut self, deck: u64, text: &str) {
        self.core.now = Instant::now();
        if let Some(when) = self.core.date_typed(text, unix_now()) {
            self.core.handle(CoreEvent::DialogResolved(
                contract::DialogResult::DateChosen { deck, when },
            ));
        }
    }
    /// Which way time goes in the album that's open: 0 = newest first, 1 = oldest first, 2 = neither,
    /// because someone arranged it.
    fn album_order(&self) -> u8 {
        self.core.album_order()
    }

    /// The "Ask about image" dialog submitted a question (task #44): the core runs it through
    /// the describe backend for the current photo and shows the answer in the description panel.
    fn ask_submitted(&mut self, question: String) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::AskSubmitted(question),
        ));
    }

    /// The password prompt's Cancel — abandon the pending archive.
    fn password_cancelled(&mut self) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::PasswordCancelled,
        ));
    }

    /// The archive "Opening…" dialog's Cancel.
    fn loading_cancelled(&mut self) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::LoadingCancelled,
        ));
    }

    /// The folder "Scanning…" dialog's Cancel (stops the walk, discards the partial result).
    fn scanning_cancelled(&mut self) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::ScanningCancelled,
        ));
    }

    // ── The ambient scan pill (④): a non-blocking, top-center native progress element that
    // replaces the modal Scanning dialog AND the in-canvas HUD chip on this host. The host
    // polls these each pump while a scan is in flight; they read the Rust-side worker handle
    // directly (no core state), and cover both the pre- and post-bootstrap phases. ──

    fn disc_notice_id(&self) -> u64 {
        self.core.disc_notice().map_or(0, |(id, _)| id)
    }

    fn disc_notice_reason(&self) -> String {
        self.core
            .disc_notice()
            .map_or("", |(_, reason)| reason)
            .to_owned()
    }

    fn answer_disc_notice(&mut self, id: u64, browse: bool) {
        self.core.answer_disc_notice(id, browse);
    }

    /// Whether the ambient scan pill should show: a walk is in flight and has outlasted the
    /// reveal delay (a fast folder never flashes a pill).
    ///
    /// Deliberately does **not** gate on `bootstrapped`: the pill is non-blocking, so unlike
    /// a modal sheet it stays up for the rest of the walk once a photo is on screen. That is
    /// why `ScanStatus` reports the two facts separately.
    fn scan_pill_visible(&self) -> bool {
        self.core.scan_status().is_some_and(|s| s.slow)
    }

    /// Another drive is still being asked what there is to open: the pill says "Opening", without a count.
    fn scan_pill_opening(&self) -> bool {
        self.core.scan_status().is_some_and(|s| s.opening)
    }

    /// The scanned folder's display name (the pill's headline).
    fn scan_pill_name(&self) -> String {
        self.core.scan_status().map(|s| s.name).unwrap_or_default()
    }

    /// Images found so far (the pill's live count).
    fn scan_pill_found(&self) -> i64 {
        self.core.scan_status().map(|s| s.found as i64).unwrap_or(0)
    }

    /// The sub-folder currently being walked (blank while it's still the root, which would
    /// just duplicate the headline — the core applies that rule now, for both shells).
    fn scan_pill_current(&self) -> String {
        self.core
            .scan_status()
            .map(|s| s.current_dir)
            .unwrap_or_default()
    }

    /// The pill's Cancel — stop the walk but **keep what streamed in** (File ▸ Stop Scanning's
    /// path: cancel, resume prefetch, "Scan stopped" toast). Never blanks the current view.
    fn scan_pill_cancel(&mut self) {
        self.core.now = Instant::now();
        // Same core path as File ▸ Stop Scanning (#131 A.2): the core runs cancel-keeps-partial
        // + the "Scan stopped" toast, and emits no dialog effect. The old shell path also closed
        // any Scanning sheet, but this host never reveals one — the ambient pill replaced the
        // modal Scanning dialog entirely (#126), so `poll_dir_scan` only ever *closes* it and
        // `shown_dialog == Scanning` never occurs in production. Matches the winit pill Cancel.
        self.core.dispatch_action(Action::CancelScan);
    }

    /// The Settings window closed. Edits were already applied live (`settings_edited` /
    /// `keymap_commit`), so this only drops the Shortcuts draft and clears the core's
    /// dialog-open state (the Cancel reaction — close, nothing further to apply).
    fn settings_closed(&mut self) {
        self.core.now = Instant::now();
        self.keymap_draft = None;
        self.keymap_dirty = false;
        self.keymap_note.clear();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::SettingsCancelled,
        ));
    }

    /// A live snapshot of whichever progress the shown dialog tracks — the host polls this
    /// each pump while a Loading (fraction) or Scanning (found + current dir) dialog is up.
    /// Both workers live in the core now (task #126), so this reads its status queries.
    fn dialog_progress(&self) -> ffi::DialogProgressFfi {
        ffi::DialogProgressFfi {
            fraction: self
                .core
                .archive_status()
                .map(|a| a.fraction)
                .unwrap_or(0.0),
            found: self.core.scan_status().map(|s| s.found as u64).unwrap_or(0),
            current_dir: self
                .core
                .scan_status()
                .map(|s| s.current_dir)
                .unwrap_or_default(),
        }
    }

    /// The native panels' background opacity setting (50–100) — the host polls this to feed
    /// the shared `panelBackground` so a live slider drag updates the panels immediately.
    fn panel_opacity(&self) -> u8 {
        self.core.settings.panel_opacity
    }

    // ── The unified native toast (④-style pill for every `show_toast`): the core holds the
    // data (native_toast suppresses the HUD raster); the host polls these each pump and draws
    // a SwiftUI pill. `toast_seq` re-triggers the entrance even for a repeated message. ──

    /// What the keys of the keyboard in use print (task #353): a line for each letter and punctuation key, with
    /// its place as `KeyMap.swift` calls it, what it prints without Shift (nothing for an accent key), and what to
    /// call it for people, with tabs between. The host sends this at the start and when the keyboard layout
    /// changes, and spells its menus' hints and its tips anew afterwards. Nothing: a US keyboard.
    fn set_keyboard(&mut self, table: &str) {
        let key = |line: &str| {
            let mut parts = line.split('\t');
            let place = BlazeKey::from_name(parts.next()?)?;
            let prints = one_char(parts.next()?);
            let shown = parts.next().unwrap_or_default().to_string();
            Some(blaze_app_core::shortcut_key::Printed {
                place,
                prints,
                shown,
            })
        };
        let keys: Vec<_> = table.lines().filter_map(key).collect();
        self.core.set_keyboard(&keys);
    }

    /// Whether a toast is currently live.
    fn toast_visible(&self) -> bool {
        self.core.toast_native.is_some()
    }

    /// What went wrong since quitting began to wait, one to a line, and only once.
    fn take_quit_failures(&mut self) -> String {
        std::mem::take(&mut self.core.quit_failures).join("\n")
    }

    /// Once [`prepare_to_quit`](Self::prepare_to_quit) said yes: what to say about changes that the photo library
    /// hasn't answered (task #355), one to a line. Empty: nothing.
    fn library_changes_unsaved(&mut self) -> String {
        self.core.library_changes_unsaved().join("\n")
    }

    /// The toast message (may be empty for an icon-only pill, e.g. rotate).
    fn toast_message(&self) -> String {
        self.core
            .toast_native
            .as_ref()
            .map(|t| t.message.clone())
            .unwrap_or_default()
    }

    /// The toast's semantic icon (0 = none) — the host maps it to an SF Symbol.
    fn toast_icon(&self) -> u8 {
        self.core
            .toast_native
            .as_ref()
            .map(|t| t.icon.to_u8())
            .unwrap_or(0)
    }

    /// Monotonic per-toast counter — the host keys its entrance animation off a change here,
    /// so an identical message firing twice still re-animates.
    fn toast_seq(&self) -> u64 {
        self.core.toast_native.as_ref().map(|t| t.seq).unwrap_or(0)
    }

    // ── The export notice (task #89): "Exported name.png" as a clickable pill — click shows
    // the file in Finder. The core owns its lifetime (5 s, held while hovered, dismissed by
    // navigation or any command); the host polls these each pump like the toast. ──

    /// Whether the export notice is up.
    fn export_notice_visible(&self) -> bool {
        self.core.export.notice.is_some()
    }

    /// Its text ("Exported clip-0h01m23s.png", "… (HDR as SDR)").
    fn export_notice_message(&self) -> String {
        self.core
            .export
            .notice
            .as_ref()
            .map(|n| n.message.clone())
            .unwrap_or_default()
    }

    /// Per-notice counter — re-animates even for a repeated name.
    fn export_notice_seq(&self) -> u64 {
        self.core.export.notice.as_ref().map(|n| n.seq).unwrap_or(0)
    }

    /// The pointer entered / left the pill: hovering holds it open.
    fn export_notice_hover(&mut self, hovering: bool) {
        self.core.now = Instant::now();
        self.core.export_notice_hover(hovering);
    }

    /// Whether a click undoes what it says, instead of showing a file.
    fn export_notice_undoes(&self) -> bool {
        self.core.export.notice.as_ref().is_some_and(|n| n.undo)
    }

    /// The pill was clicked: show the file in Finder (a `RevealPath` effect), or bring the selection
    /// back, and dismiss it. The host drains effects afterwards.
    fn export_notice_click(&mut self) {
        self.core.now = Instant::now();
        self.core.notice_clicked();
    }

    // ── Export mode's panel (task #89, rung 2): the same pull pattern as the Inspector —
    // `PanelsChanged` → `export_refresh` → the getters. Edits go back through the setters;
    // the host drains effects after each (the core re-signals `PanelsChanged`). ──

    /// Whether the Export panel should show (the mode on, not `Tab`-hidden or under Help).
    fn export_panel_visible(&self) -> bool {
        self.core.export_panel_visible()
    }

    /// Snapshot the panel model for the getters below.
    fn export_refresh(&mut self) {
        self.export_snapshot = Some(self.core.export_panel());
    }

    /// The item's file name ("" on the empty deck).
    fn export_source_name(&self) -> String {
        self.export_src()
            .map(|s| s.name.clone())
            .unwrap_or_default()
    }

    /// What exactly is exported when it isn't the file's own image ("Frame at 1:23"), or "".
    fn export_source_frame(&self) -> String {
        self.export_src()
            .and_then(|s| s.frame.clone())
            .unwrap_or_default()
    }

    /// The source size as displayed ("4000 × 3000"), or "" when unknown.
    fn export_source_dims(&self) -> String {
        self.export_src()
            .and_then(|s| s.dims)
            .map(blaze_app_core::export_panel::dims_label)
            .unwrap_or_default()
    }

    /// The original file's size ("300 KB") for the source line, "" until the preview has
    /// read it, and always for a frame or a 3D model's view.
    fn export_source_size(&self) -> String {
        self.export_snapshot
            .as_ref()
            .map(|p| p.preview.source_size_text())
            .unwrap_or_default()
    }

    /// The output size ("2048 × 1536"), or "" when unknown.
    fn export_output_dims(&self) -> String {
        self.export_snapshot
            .as_ref()
            .and_then(|p| p.output_dims)
            .map(blaze_app_core::export_panel::dims_label)
            .unwrap_or_default()
    }

    /// Why this item can't be exported, or "".
    fn export_blocked(&self) -> String {
        self.export_src()
            .and_then(|s| s.blocked.clone())
            .unwrap_or_default()
    }

    fn export_can_export(&self) -> bool {
        self.export_snapshot.as_ref().is_some_and(|p| p.can_export)
    }

    /// The format's wire code (`FormatChoice::code`): 0 PNG, 1 JPEG, 2 WebP, 3 AVIF,
    /// 4 JPEG XL, 5 HEIC, 6 TIFF.
    fn export_format(&self) -> u8 {
        self.export_settings().format.code()
    }

    /// The Format menu: the formats this build writes, in order.
    fn export_format_count(&self) -> usize {
        self.export_snapshot.as_ref().map_or(0, |p| p.formats.len())
    }

    fn export_format_code_at(&self, index: usize) -> u8 {
        self.export_snapshot
            .as_ref()
            .and_then(|p| p.formats.get(index))
            .map_or(0, |f| f.code())
    }

    fn export_format_label_at(&self, index: usize) -> String {
        self.export_snapshot
            .as_ref()
            .and_then(|p| p.formats.get(index))
            .map(|f| f.label().to_string())
            .unwrap_or_default()
    }

    /// Whether the format has a Quality slider (the lossy-capable ones).
    fn export_has_quality(&self) -> bool {
        self.export_settings().stored_quality().is_some()
    }

    /// The current format's quality (each lossy format keeps its own), shown even while
    /// Lossless is on.
    fn export_quality(&self) -> u8 {
        self.export_settings().stored_quality().unwrap_or(0)
    }

    /// Whether the slider is live: not while Lossless is on.
    fn export_quality_enabled(&self) -> bool {
        self.export_settings().quality().is_some()
    }

    /// Whether the format has a Lossless checkbox (WebP, JPEG XL).
    fn export_has_lossless(&self) -> bool {
        self.export_settings().lossless().is_some()
    }

    fn export_lossless(&self) -> bool {
        self.export_settings().lossless().unwrap_or(false)
    }

    /// 0 Faster, 1 Balanced, 2 Smallest.
    fn export_png_compression(&self) -> u8 {
        self.export_settings().png.code()
    }

    /// The size choice as a wire code (`SizeChoice::code`): 0 = full size; else the kind in
    /// the top four bits (0 long edge, 1 width, 2 height, 3 percentage) and the number below.
    fn export_size(&self) -> u32 {
        self.export_settings().size.code()
    }

    /// The Size pop-up's ready-made sizes. A custom size isn't listed: the pop-up shows
    /// Custom and the row under it gives the size (`export_size_custom_by`).
    fn export_size_count(&self) -> usize {
        self.export_snapshot.as_ref().map_or(0, |p| {
            p.sizes.iter().filter(|o| o.choice.is_preset()).count()
        })
    }

    fn export_size_code_at(&self, index: usize) -> u32 {
        self.export_size_at(index).map_or(0, |o| o.choice.code())
    }

    fn export_size_label_at(&self, index: usize) -> String {
        self.export_size_at(index)
            .map(|o| o.label.clone())
            .unwrap_or_default()
    }

    fn export_size_enabled_at(&self, index: usize) -> bool {
        self.export_size_at(index).is_some_and(|o| o.enabled)
    }

    fn export_strip_metadata(&self) -> bool {
        self.export_settings().strip_metadata
    }

    fn export_note_count(&self) -> usize {
        self.export_snapshot.as_ref().map_or(0, |p| p.notes.len())
    }

    fn export_note_at(&self, index: usize) -> String {
        self.export_snapshot
            .as_ref()
            .and_then(|p| p.notes.get(index).cloned())
            .unwrap_or_default()
    }

    fn export_set_format(&mut self, code: u8) {
        if let Some(f) = blaze_app_core::export_panel::FormatChoice::from_code(code) {
            self.core.now = Instant::now();
            self.core.export_set_format(f);
        }
    }

    fn export_set_quality(&mut self, quality: u8) {
        self.core.now = Instant::now();
        self.core.export_set_quality(quality);
    }

    fn export_set_lossless(&mut self, on: bool) {
        self.core.now = Instant::now();
        self.core.export_set_lossless(on);
    }

    fn export_set_png_compression(&mut self, code: u8) {
        if let Some(c) = blaze_app_core::export_panel::PngCompression::from_code(code) {
            self.core.now = Instant::now();
            self.core.export_set_png_compression(c);
        }
    }

    fn export_set_size(&mut self, code: u32) {
        self.core.now = Instant::now();
        self.core
            .export_set_size(blaze_app_core::export_panel::SizeChoice::from_code(code));
    }

    fn export_set_strip_metadata(&mut self, strip: bool) {
        self.core.now = Instant::now();
        self.core.export_set_strip_metadata(strip);
    }

    /// The live preview's File size row (rung 3): "412 KB (42%)" once made (the share of the
    /// original file when that's known), "Calculating…" while it's being made, "" with
    /// nothing to preview.
    fn export_file_size(&self) -> String {
        self.export_snapshot
            .as_ref()
            .map(|p| p.preview.size_text())
            .unwrap_or_default()
    }

    /// Whether the Export / Original control applies.
    fn export_preview_can_flick(&self) -> bool {
        self.export_snapshot
            .as_ref()
            .is_some_and(|p| p.preview.can_flick())
    }

    /// The side on screen: 0 the export, 1 the original.
    fn export_preview_side(&self) -> u8 {
        match self.export_snapshot.as_ref().map(|p| p.preview.side) {
            Some(blaze_app_core::export_preview::Side::Original) => 1,
            _ => 0,
        }
    }

    /// Whether unchecking Strip metadata keeps category `kind` (0 camera, 1 copyright,
    /// 2 location, 3 generation, 4 original profile).
    fn export_keep(&self, kind: u8) -> bool {
        blaze_app_core::export_panel::MetadataKind::from_code(kind)
            .is_some_and(|k| self.core.export.draft.keep.get(k))
    }

    fn export_set_keep(&mut self, kind: u8, on: bool) {
        if let Some(k) = blaze_app_core::export_panel::MetadataKind::from_code(kind) {
            self.core.now = Instant::now();
            self.core.export_set_keep(k, on);
        }
    }

    /// Whether the photo on screen has anything in category `kind` (greyed otherwise).
    fn export_keep_available(&self, kind: u8) -> bool {
        blaze_app_core::export_panel::MetadataKind::from_code(kind)
            .is_some_and(|k| self.core.export_keep_available(k))
    }

    /// The export is smaller than the original: "Show at export size" applies (F20).
    fn export_preview_resized(&self) -> bool {
        self.export_snapshot
            .as_ref()
            .is_some_and(|p| p.preview.resized)
    }

    /// "Show at export size" is on.
    fn export_preview_own_size(&self) -> bool {
        self.export_snapshot
            .as_ref()
            .is_some_and(|p| p.preview.own_size)
    }

    /// The panel's "Show at export size" checkbox (F20).
    fn export_set_preview_own_size(&mut self, on: bool) {
        self.core.now = Instant::now();
        self.core.export_set_preview_own_size(on);
    }

    /// The panel's Export / Original control (`Y` flicks; a hold peeks).
    fn export_set_preview_side(&mut self, side: u8) {
        self.core.now = Instant::now();
        self.core.export_set_preview_side(if side == 1 {
            blaze_app_core::export_preview::Side::Original
        } else {
            blaze_app_core::export_preview::Side::Export
        });
    }

    /// Whether Export mode's preview covers the screen (rung 3). The host hides a native
    /// video layer (AVPlayer / sample buffer) meanwhile — it sits above the Metal layer the
    /// preview is drawn into, so a paused MP4's preview would otherwise be invisible.
    fn export_preview_covering(&self) -> bool {
        self.core.export.preview.last_target.is_some()
    }

    /// The Size menu's **Custom**: show the Custom row under it (the export doesn't change
    /// until a number is entered).
    fn export_choose_custom_size(&mut self) {
        self.core.now = Instant::now();
        self.core.export_size_custom();
    }

    /// The Custom row's "Resize by" (0 long edge, 1 width, 2 height, 3 percentage), or 255
    /// when the Size menu isn't on Custom.
    fn export_size_custom_by(&self) -> u8 {
        self.export_snapshot
            .as_ref()
            .and_then(|p| p.custom)
            .map_or(u8::MAX, |c| c.by.code())
    }

    /// The Custom row's number; 0 for a blank field (the image's size isn't known yet).
    fn export_size_custom_value(&self) -> u32 {
        self.export_snapshot
            .as_ref()
            .and_then(|p| p.custom)
            .and_then(|c| c.value)
            .unwrap_or(0)
    }

    /// The Custom row's "Resize by": the core keeps the export the size it was.
    fn export_set_size_by(&mut self, by: u8) {
        if let Some(by) = blaze_app_core::export_panel::SizeBy::from_code(by) {
            self.core.now = Instant::now();
            self.core.export_set_size_by(by);
        }
    }

    /// The Custom row's number, entered. `false` (nothing changes) when it's out of range.
    fn export_set_custom_size(&mut self, by: u8, value: u32) -> bool {
        let Some(by) = blaze_app_core::export_panel::SizeBy::from_code(by) else {
            return false;
        };
        self.core.now = Instant::now();
        self.core.export_set_custom_size(by, value)
    }

    /// The line under the Custom row while a number is typed: the size it gives this image
    /// ("1500 × 1000"), or what range to enter.
    fn export_custom_size_readout(&self, by: u8, text: String) -> String {
        let Some(by) = blaze_app_core::export_panel::SizeBy::from_code(by) else {
            return String::new();
        };
        blaze_app_core::export_panel::CustomSize::readout(
            by,
            &text,
            self.export_src().and_then(|s| s.dims),
        )
    }

    /// The panel's ✕.
    fn export_close(&mut self) {
        self.core.now = Instant::now();
        self.core.export_close();
    }

    /// The panel's Export… button — the save sheet follows (a `ShowSavePanel` effect once the
    /// name suggestion lands; the host keeps pumping).
    fn export_commit(&mut self) {
        self.core.now = Instant::now();
        self.core.export_commit();
    }

    // (Rust-side helpers for the getters above — not bridged.)
    fn export_src(&self) -> Option<&blaze_app_core::export_panel::PanelSource> {
        self.export_snapshot
            .as_ref()
            .and_then(|p| p.source.as_ref())
    }

    fn export_settings(&self) -> blaze_app_core::export_panel::ExportSettings {
        self.export_snapshot
            .as_ref()
            .map_or(self.core.export.draft, |p| p.settings)
    }

    fn export_size_at(&self, index: usize) -> Option<&blaze_app_core::export_panel::SizeOption> {
        self.export_snapshot
            .as_ref()
            .and_then(|p| p.sizes.iter().filter(|o| o.choice.is_preset()).nth(index))
    }

    // ── The native one-line info readout (`i`): the last HUD element to go native. The core
    // owns the toggle + the content; the host draws a small bottom-corner SwiftUI pill. ──

    /// Whether the info line should show (`i` on + a photo loaded).
    fn info_line_visible(&self) -> bool {
        self.core.info_line_visible()
    }

    /// The date going by while someone moves fast, or empty (task #268). "-" = this one has no date,
    /// but the place stays.
    fn date_passing(&self) -> String {
        let date = self.core.date_passing();
        date.map_or(String::new(), |d| if d.is_empty() { "-".into() } else { d })
    }

    /// How to write it, as in the settings form.
    fn date_passing_style(&self) -> u8 {
        passing_date_code(self.core.settings.passing_date)
    }

    /// The readout's main text: `rel · W×H[· Live]` (the codec is a separate pill).
    fn info_line_text(&self) -> String {
        self.core.info_line_main().unwrap_or_default()
    }

    /// The codec label (e.g. `JPEG`) — the host renders it in a small capsule.
    fn info_line_codec(&self) -> String {
        self.core.info_line_codec()
    }

    /// The displayed item's decode-failure reason (task #127): non-empty when the
    /// current file could not be decoded by any rung of the ladder. The host shows a
    /// "can't display this image" placeholder over the canvas with this as the
    /// subtitle; empty means the image decoded (possibly recovered).
    fn current_decode_error(&self) -> String {
        self.core.current_decode_error()
    }

    /// Whether that failure is only information (task #171): a valid file with nothing to
    /// show, which the placeholder presents as a note rather than an error.
    fn current_nothing_to_show(&self) -> bool {
        self.core.current_nothing_to_show()
    }

    /// The title of that note.
    /// The item on screen is an Apple photo library: the card has a button to open the one of the Photos app.
    fn photo_library_presented(&self) -> bool {
        self.core.photo_library_presented()
    }

    fn current_failure_title(&self) -> String {
        self.core.current_failure_title().to_string()
    }

    /// The displayed item's bare file name — the "can't display this image" placeholder
    /// names the file (task #127).
    fn current_file_name(&self) -> String {
        self.core.current_file_name()
    }

    /// Whether the current photo is a Live Photo — the host shows the livephoto mark by the
    /// codec instead of "Live" text.
    fn info_line_is_live(&self) -> bool {
        self.core.info_line_is_live()
    }

    /// Whether the current photo is in the Shared Library of Apple's Photos (task #302).
    fn info_line_is_shared(&self) -> bool {
        self.core.info_line_is_shared()
    }

    /// Whether the current photo is an animated image (GIF/APNG/…) — the host shows a motion
    /// mark by the codec. Mutually exclusive with `info_line_is_live`.
    fn info_line_is_animated(&self) -> bool {
        self.core.info_line_is_animated()
    }

    /// Whether the current item is a video (task 79.9) — the host shows a film mark by the
    /// codec. Mutually exclusive with the live/animated marks.
    fn info_line_is_video(&self) -> bool {
        self.core.info_line_is_video()
    }

    fn info_line_is_audio(&self) -> bool {
        self.core.info_line_is_audio()
    }

    /// The card for a song without a cover (task #179): the icon's text, the title, the artist, and
    /// then a label and a value for each row. Empty when there is none.
    fn song_card(&self) -> Vec<String> {
        let Some(card) = self.core.song_card() else {
            return Vec::new();
        };
        let head = [&card.format, &card.title, &card.artist].map(String::clone);
        let rows = card.rows.iter();
        let rows = rows.flat_map(|(label, value)| [label.to_string(), value.clone()]);
        head.into_iter().chain(rows).collect()
    }

    /// Where it may go, in points: the height, and how far that is above the window's bottom.
    fn song_card_height(&self) -> f32 {
        self.core.song_card_room().0
    }

    fn song_card_bottom(&self) -> f32 {
        self.core.song_card_room().1
    }

    /// A tracker module's notes, while it plays (task #294).
    fn module_notes(&self) -> ffi::ModuleNotesFfi {
        let (notes, frame) = (self.core.module_notes(), self.core.module_notes_frame());
        let Some((notes, frame)) = notes.zip(frame) else {
            return ffi::ModuleNotesFfi {
                key: 0,
                cell: 0,
                gap: 0,
                bottom: 0.0,
                card_bottom: -1.0,
                card_width: 0.0,
            };
        };
        ffi::ModuleNotesFfi {
            key: notes.key,
            cell: notes.layout.cell,
            gap: notes.layout.gap,
            bottom: frame.bottom,
            card_bottom: frame.card_bottom.unwrap_or(-1.0),
            card_width: frame.card_width,
        }
    }

    fn module_row_numbers(&self) -> Vec<i32> {
        let rows = self.core.module_notes().map_or(&[][..], |n| &n.rows);
        let number = |n: Option<usize>| n.map_or(-1, |n| n as i32);
        rows.iter().map(|r| number(r.number)).collect()
    }

    fn module_row_text(&self) -> Vec<String> {
        let rows = self.core.module_notes().map_or(&[][..], |n| &n.rows);
        rows.iter().map(|r| r.text.clone()).collect()
    }

    fn module_channels(&self) -> Vec<u32> {
        let channels = self.core.module_notes().map_or(&[][..], |n| &n.channels);
        channels.iter().map(|&c| c as u32).collect()
    }

    fn module_levels(&self) -> Vec<f32> {
        self.core.module_levels().to_vec()
    }

    fn module_card_lines(&self) -> Vec<String> {
        self.core.module_card_lines().to_vec()
    }

    /// The playback bar is a song's, which has no tracks to choose from.
    fn song_showing(&self) -> bool {
        self.core.audio_bar().is_some()
    }

    /// How long the song of a session is, once its decoder says.
    fn song_length(&mut self, session: u64, seconds: f64) {
        let length = std::time::Duration::try_from_secs_f64(seconds).ok();
        let length = length.filter(|l| !l.is_zero());
        self.core.audio_track_duration(session, length);
    }

    /// A song has ended, but not because that was all of it.
    fn song_ended_early(&mut self, session: u64) {
        self.core.audio_track_ended_early(session);
    }

    /// Where chapters begin on the strip, in points from its left edge.
    fn waveform_marks(&self) -> Vec<f32> {
        self.core.waveform_strip().marks.clone()
    }

    /// The times below it, zoomed in, and where their middles are.
    fn waveform_times(&self) -> Vec<String> {
        let times = self.core.waveform_strip().times.iter();
        times.map(|t| t.1.clone()).collect()
    }

    fn waveform_time_places(&self) -> Vec<f32> {
        let times = self.core.waveform_strip().times.iter();
        times.map(|t| t.0).collect()
    }

    /// In points.
    fn waveform_width(&self) -> f32 {
        self.core.waveform_strip().width
    }

    /// Where the strip and the line are right now, and the buttons around it.
    fn waveform_view(&self) -> ffi::WaveformViewFfi {
        let view = self.core.waveform_view(Instant::now());
        ffi::WaveformViewFfi {
            strip: view.strip,
            has_line: view.line.is_some(),
            line: view.line.unwrap_or(0.0),
            speed: view.speed,
            zoomed: view.zoomed,
            buttons: view.buttons,
            closer: view.closer,
            beside: view.beside,
            stacked: view.stacked,
            back_beside: view.back_beside,
        }
    }

    /// "42:10", if there's a way back to it.
    fn waveform_back(&self) -> String {
        let view = self.core.waveform_view(Instant::now());
        view.back.unwrap_or_default()
    }

    fn waveform_go_back(&mut self) {
        self.core.now = Instant::now();
        self.core.waveform_go_back();
    }

    fn waveform_zoom(&mut self, closer: bool) {
        self.core.now = Instant::now();
        self.core.waveform_zoom_by_button(closer);
    }

    /// Where the waveform of the song on screen goes (task #179).
    fn waveform_frame(&self) -> ffi::WaveformFrameFfi {
        let frame = self.core.waveform_frame();
        ffi::WaveformFrameFfi {
            valid: frame.is_some(),
            width: frame.map_or(0.0, |f| f.width),
            height: frame.map_or(0.0, |f| f.height),
            bottom: frame.map_or(0.0, |f| f.bottom),
            title_bottom: frame.map_or(0.0, |f| f.title_bottom),
            over_cover: frame.is_some_and(|f| f.over_cover),
            colored: frame.is_some_and(|f| f.colored),
        }
    }

    fn playing_title(&self) -> Vec<String> {
        let title = self.core.playing_title();
        title.map_or_else(Vec::new, |(place, title)| vec![place, title.into()])
    }

    /// The strip on `rows` pixels, one wide for each column: red, green, blue and alpha from the top left. For the part
    /// that's played or for what's to come. The plain waveform is in this `color` (0xRRGGBB), its peaks and its loudness
    /// this strong.
    fn waveform_picture(
        &self,
        rows: usize,
        played: bool,
        color: u32,
        peaks: f32,
        levels: f32,
        dark: bool,
    ) -> Vec<u8> {
        let [_, red, green, blue] = color.to_be_bytes();
        let ink = ([red, green, blue], [peaks, levels]);
        self.core.waveform_picture(rows, played, ink, dark)
    }

    fn waveform_key(&self) -> u64 {
        self.core.waveform_strip().key
    }

    fn spectrogram_key(&self) -> u64 {
        self.core.spectrogram().map_or(0, |s| s.0)
    }

    fn spectrogram_pixels(&self) -> Vec<u8> {
        let picture = self.core.spectrogram().map(|(_, draw)| draw());
        picture.map(|p| p.rgba).unwrap_or_default()
    }

    fn spectrogram_rows(&self) -> usize {
        blaze_app_core::spectrogram::BANDS
    }

    /// The audio files that the Open dialog offers, with spaces between. Empty while audio is off.
    fn audio_extensions(&self) -> String {
        let all: Vec<_> = blaze_app_core::audio::extensions().collect();
        all.join(" ")
    }

    /// The same for texts, books and scene art. There's no way to all files in the Mac's dialog, so it has every kind of text.
    fn text_extensions(&self) -> String {
        blaze_app_core::text_file::names::to_open(true).join(" ")
    }

    /// The display link can be asleep during a long hover on a paused movie.
    fn set_video_controls_held(&mut self, held: bool) {
        self.core.now = Instant::now();
        self.core.set_video_controls_held(held);
    }

    /// Pull the in-RAM archive-video container bytes stashed for a `PlayVideoBytes` effect
    /// (macOS archive playback). The host wraps them in a resource loader for `AVPlayer`, which reads them where
    /// they are: a film can be gigabytes, and its subtitles and its transcription read the same ones.
    /// Consumes the stash; empty if none pending.
    fn take_pending_video_bytes(&mut self) -> VideoBytes {
        VideoBytes(self.core.take_pending_video_bytes())
    }

    /// Pull the archive-video **poster** bytes stashed for `request_id` (macOS). The host
    /// generates a poster frame from them and returns it via `video_poster_ready`.
    fn take_pending_poster_bytes(&mut self, request_id: u64) -> VideoBytes {
        VideoBytes(self.core.take_pending_poster_bytes(request_id))
    }

    /// Deliver a shell-generated archive-video poster (macOS): `ptr`/`len` point at the
    /// host's RGBA8 pixels (`w*h*4`), copied here into the resident ring via the normal
    /// upload path. `ptr` must be valid for `len` bytes for this synchronous call (the host
    /// passes it from `Data.withUnsafeBytes`, which outlives the call).
    fn video_poster_ready(
        &mut self,
        request_id: u64,
        item: u64,
        w: u32,
        h: u32,
        data_ptr: usize,
        len: usize,
    ) {
        let rgba = if data_ptr == 0 || len == 0 {
            Vec::new()
        } else {
            // SAFETY: the Swift host passes a live `Data` buffer pointer for the call's duration.
            unsafe { std::slice::from_raw_parts(data_ptr as *const u8, len).to_vec() }
        };
        self.core
            .video_poster_ready(request_id, item as usize, w, h, rgba);
    }

    /// The frame that `GrabVideoFrame` asked for: `w*h*4` bytes of RGBA8 at `data_ptr`, copied during
    /// the call. None when the player couldn't give one.
    fn library_frame_ready(
        &mut self,
        request_id: u64,
        w: u32,
        h: u32,
        data_ptr: usize,
        len: usize,
    ) {
        let rgba = if data_ptr == 0 || len == 0 {
            Vec::new()
        } else {
            // SAFETY: the Swift host passes a live `Data` buffer pointer for the call's duration.
            unsafe { std::slice::from_raw_parts(data_ptr as *const u8, len).to_vec() }
        };
        self.core.library_frame_ready(request_id, w, h, rgba);
    }

    /// Deliver an archive video's stream facts (macOS), probed by the host via AVFoundation
    /// since Rust can't open an `AVAsset` from bytes — populates the inspector's video rows.
    fn archive_video_meta_ready(
        &mut self,
        deck: u64,
        item: u64,
        codec: String,
        fps_milli: u32,
        duration_ms: i64,
        has_audio: bool,
    ) {
        self.core.archive_video_meta_ready(
            deck,
            item as usize,
            codec,
            fps_milli,
            duration_ms,
            has_audio,
        );
    }

    /// Which deck the items are from, for an answer that takes a while.
    fn deck_of_details(&self) -> u64 {
        self.core.details_gen
    }

    /// The current item's video-layer placement (task 79.9 phase 3) — the still
    /// renderer's geometry, so the host places the `AVPlayerLayer` identically to a photo.
    fn video_placement(&self) -> ffi::VideoPlacementFfi {
        match self.core.video_placement() {
            Some((x, y, w, h, rotation)) => ffi::VideoPlacementFfi {
                valid: true,
                x,
                y,
                w,
                h,
                rotation,
            },
            None => ffi::VideoPlacementFfi {
                valid: false,
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
                rotation: 0,
            },
        }
    }

    // ── Subtitles (task #90). The core rasterizes the cue to a premultiplied RGBA8 bitmap
    // (physical px, so it's Retina-sharp) and gives the rect to draw it in (logical points).
    // Swift pulls the pixels only when the generation changes — the `thumb_rgba` contract.──

    /// Bumped whenever the overlay changes; `0` = nothing showing. Swift caches its
    /// `CGImage` against this and skips the pixel pull when it's unchanged — which is
    /// almost every frame, since a cue lives for seconds.
    /// Blaze draws subtitles for the film on screen, so the system's player must not.
    fn draws_subtitles(&self) -> bool {
        self.core.subtitles.draws()
    }

    fn subtitle_gen(&self) -> u64 {
        self.core.subtitles.gen()
    }

    fn subtitle_width(&self) -> u32 {
        self.core.subtitles.bitmap().map(|b| b.w).unwrap_or(0)
    }

    fn subtitle_height(&self) -> u32 {
        self.core.subtitles.bitmap().map(|b| b.h).unwrap_or(0)
    }

    /// The overlay's **premultiplied** RGBA8 pixels — note the difference from
    /// `thumb_rgba`, which is straight alpha: the CGImage must be built with
    /// `.premultipliedLast`, or every antialiased glyph edge and the whole translucent
    /// background come out wrong.
    fn subtitle_rgba(&self) -> Vec<u8> {
        self.core
            .subtitles
            .bitmap()
            .map(|b| b.rgba.clone())
            .unwrap_or_default()
    }

    /// Where to draw it, in **logical points**, top-left origin (the `video_placement`
    /// convention — the Swift view flips to AppKit's bottom-left).
    fn subtitle_rect(&self) -> ffi::VideoPlacementFfi {
        match self.core.subtitles.rect() {
            Some(r) => ffi::VideoPlacementFfi {
                valid: true,
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
                rotation: 0,
            },
            None => ffi::VideoPlacementFfi {
                valid: false,
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
                rotation: 0,
            },
        }
    }

    // ── The native play hint (▶/Live Photo on a motion item): the last HUD overlay to go
    // native. The core signals *when* to flash it (seq) + *what* it is (kind); the host owns
    // the pill, its 3s fade, hover-to-hold, and click-to-play (via menu_action "play_pause").──

    /// 0 = none (still / already playing), 1 = Live Photo, 2 = another animation.
    /// An archive door has no pill — its affordance is the door card (task #105).
    fn play_hint_kind(&self) -> u8 {
        self.core.play_hint_kind()
    }

    /// Bumped when a fresh motion item settles — the host flashes the hint on a change.
    fn play_hint_seq(&self) -> u64 {
        self.core.play_hint_seq
    }

    // ── The archive door card (task #105). A door's frame is a 1×1 transparent sentinel,
    // so this card is an archive's ENTIRE on-screen presence: the host draws it as chrome
    // over the letterbox, and `P` (or a click on it) goes in. The artwork is deliberately
    // absent from the snapshot — it's a static asset the host pulls once via `door_art_*`
    // and caches, never ~2.5 MiB cloned per pump.──

    /// The presented door's card, or `visible: false` on anything else. One crossing rather
    /// than a gate plus three accessors: the gate would repeat the same work the card does
    /// (a `displayed_item` lookup + path typing — no I/O either way), and an absent card's
    /// three `String`s are empty, which allocate nothing.
    fn door_card(&self) -> ffi::DoorCardFfi {
        match self.core.door_card() {
            Some(c) => ffi::DoorCardFfi {
                visible: true,
                diz: diz_id(&c.contents),
                name: c.name,
                format: c.format,
                shortcut: c.shortcut,
            },
            None => ffi::DoorCardFfi {
                visible: false,
                diz: 0,
                name: String::new(),
                format: String::new(),
                shortcut: String::new(),
            },
        }
    }

    /// Settings > Text > ANSI Art (task #173): 0 automatic, 1 a DOS screen, 2 square pixels,
    /// in the order of `AnsiArtLook::ALL`.
    fn ansi_art_look(&self) -> u8 {
        use blaze_app_core::settings::AnsiArtLook;
        let chosen = self.core.settings.ansi_art_look;
        let at = AnsiArtLook::ALL
            .iter()
            .position(|(look, _)| *look == chosen);
        at.unwrap_or(0) as u8
    }

    /// Somebody has chosen another. A number that's none of them is automatic.
    fn set_ansi_art_look(&mut self, look: u8) {
        use blaze_app_core::settings::AnsiArtLook;
        let chosen = AnsiArtLook::ALL.get(usize::from(look));
        self.core.now = Instant::now();
        self.core
            .set_ansi_art_look(chosen.map_or(AnsiArtLook::AsFile, |(look, _)| *look));
    }

    /// The `FILE_ID.DIZ` of the ZIP on screen as a small picture (task #173): its width in
    /// pixels, one for each of the DOS font's. `0` without one. The host fetches these four
    /// once for each [`DoorCardFfi::diz`], never every pump.
    fn door_diz_width(&self) -> u32 {
        self.core.door_diz().map_or(0, |diz| diz.width)
    }

    fn door_diz_height(&self) -> u32 {
        self.core.door_diz().map_or(0, |diz| diz.height)
    }

    /// Its pixels, RGBA8 and opaque. Empty without one.
    fn door_diz_rgba(&self) -> Vec<u8> {
        let diz = self.core.door_diz();
        diz.map_or(Vec::new(), |diz| diz.rgba.as_ref().clone())
    }

    /// Its words, a line for each row, for whoever has the card read aloud.
    fn door_diz_text(&self) -> String {
        self.core.door_diz().map_or(String::new(), |diz| diz.text)
    }

    /// What's in the archive on screen (task #419): "coming", "known", "nothing" (known as well, and there's nothing to open) or "note", the size of the file, what's in it in words, how
    /// many names there are at the top of it, and then for each of the first ones its sign, its name and its size. For a note it's the sentence that stands in place of the names.
    /// Empty when the card has only the picture.
    fn door_contents(&self) -> Vec<String> {
        use blaze_app_core::app_core_impl::archive_look::Contents;
        let Some(card) = self.core.door_card() else {
            return Vec::new();
        };
        let head = |state: &str, what: &str, count: usize| {
            [state, &card.size, what, &count.to_string()]
                .map(String::from)
                .to_vec()
        };
        match &card.contents {
            Contents::Unknown => Vec::new(),
            Contents::Coming => head("coming", "", 0),
            Contents::Encrypted | Contents::Damaged => {
                let mut all = head("note", "", 0);
                all.extend(card.contents.note().map(String::from));
                all
            }
            Contents::Known(inside) => {
                let state = if inside.opens { "known" } else { "nothing" };
                let mut all = head(state, &inside.what, inside.count);
                for row in &inside.rows {
                    let sign = format!("{:?}", row.sign);
                    all.extend([sign, row.name.clone(), row.detail.clone()]);
                }
                all
            }
        }
    }

    /// Whether that archive's card has a padlock.
    fn door_locked(&self) -> bool {
        self.core
            .door_card()
            .is_some_and(|card| card.contents.is_locked())
    }

    /// Horizontal placement from Settings: 0 = left, 1 = center, 2 = right (default).
    fn info_line_align(&self) -> u8 {
        use blaze_app_core::settings::InfoLineAlign;
        match self.core.settings.info_line_align {
            InfoLineAlign::Left => 0,
            InfoLineAlign::Center => 1,
            InfoLineAlign::Right => 2,
        }
    }

    /// The current settings as the flat form the Settings window binds to (NS2 item 5).
    /// `refresh_hz` rides along as the max-speed slider's ceiling (out-only).
    fn settings_form(&self) -> ffi::SettingsFormFfi {
        use blaze_app_core::settings::{
            AppearanceMode, CopyPhoto, CursorAutoHide, DescribeBackend, Downloads, EscFullscreen,
            InfoLineAlign, ScaleModePref, ScrollAction, StartupMode,
        };
        let s = &self.core.settings;
        let hz = self.core.refresh_hz().max(1);
        // An uncapped (0) or ≥refresh saved rate shows pinned at the ceiling (egui parity).
        let max_fps = if s.max_advance_rate == 0 || s.max_advance_rate >= hz {
            hz
        } else {
            s.max_advance_rate
        };
        ffi::SettingsFormFfi {
            start_speed: s.start_speed,
            ramp_secs: s.ramp_secs,
            max_fps,
            refresh_hz: hz,
            hold_delay_ms: s.hold_delay_ms,
            scroll_action: match s.scroll_action {
                ScrollAction::Pan => 0,
                ScrollAction::Zoom => 1,
            },
            recursive: s.recursive,
            scale_mode: match s.scale_mode {
                ScaleModePref::Fit => 0,
                ScaleModePref::Fill => 1,
                ScaleModePref::Original => 2,
            },
            appearance_mode: match s.appearance_mode {
                AppearanceMode::System => 0,
                AppearanceMode::Light => 1,
                AppearanceMode::Dark => 2,
            },
            info_line_align: match s.info_line_align {
                InfoLineAlign::Left => 0,
                InfoLineAlign::Center => 1,
                InfoLineAlign::Right => 2,
            },
            show_image_info: s.show_image_info,
            glass_toolbar: s.glass_toolbar,
            info_show_folder: s.info_show_folder,
            info_show_filename: s.info_show_filename,
            info_show_resolution: s.info_show_resolution,
            info_show_codec: s.info_show_codec,
            letterbox_r: s.letterbox[0],
            letterbox_g: s.letterbox[1],
            letterbox_b: s.letterbox[2],
            letterbox_light_r: s.letterbox_light[0],
            letterbox_light_g: s.letterbox_light[1],
            letterbox_light_b: s.letterbox_light[2],
            panel_opacity: s.panel_opacity,
            model_color_r: s.model_color[0],
            model_color_g: s.model_color[1],
            model_color_b: s.model_color[2],
            model_cut_color_r: s.model_cut_color[0],
            model_cut_color_g: s.model_cut_color[1],
            model_cut_color_b: s.model_cut_color[2],
            model_spin_rpm: s.model_spin_rpm,
            startup_mode: match s.startup_mode {
                StartupMode::Fullscreen => 0,
                StartupMode::Windowed => 1,
                StartupMode::Remember => 2,
            },
            esc_fullscreen: match s.esc_fullscreen {
                EscFullscreen::Quit => 0,
                EscFullscreen::Ask => 1,
                EscFullscreen::Leave => 2,
            },
            copy_photo: match s.copy_photo {
                CopyPhoto::Ask => 0,
                CopyPhoto::Picture => 1,
                CopyPhoto::WithFile => 2,
            },
            library_downloads: match s.library_downloads {
                Downloads::Conserve => 0,
                Downloads::Automatic => 1,
                Downloads::Full => 2,
            },
            passing_date: passing_date_code(s.passing_date),
            slideshow_interval_secs: s.slideshow_interval_secs,
            deinterlace: s.deinterlace,
            movie_night_mode: s.movie_night_mode,
            sound_picture: s.sound_picture as u8,
            continuous_episodes: s.continuous_episodes,
            slideshow_motion: s.slideshow_motion,
            cursor_auto_hide: match s.cursor_auto_hide {
                CursorAutoHide::Always => 0,
                CursorAutoHide::Playback => 1,
                CursorAutoHide::Never => 2,
            },
            picker_fixed: s.picker_dir.is_some(),
            picker_dir: s
                .picker_dir
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            mute_live_audio: s.mute_live_audio,
            describe_backend: match s.describe_backend {
                DescribeBackend::Auto => 0,
                DescribeBackend::AppleOnDevice => 1,
                DescribeBackend::LocalEndpoint => 2,
            },
            describe_endpoint: s.describe_endpoint.clone(),
            describe_model: s.describe_model.clone(),
            describe_prompt: s.describe_prompt.clone().unwrap_or_default(),
            describe_max_tokens: s.describe_max_tokens,
            describe_auto: s.describe_auto,
            speak_descriptions: s.speak_descriptions,
        }
    }

    /// A live edit from the auto-saving Settings window (macOS idiom — no Save button):
    /// fold the form onto the current settings and, when something actually changed,
    /// hand it to the core to apply + persist (`SettingsEdited`, window stays open).
    /// The unchanged case is a hard no-op, so the window's initial load echo and the
    /// close-time flush never touch disk.
    fn settings_edited(&mut self, form: ffi::SettingsFormFfi) {
        self.core.now = Instant::now();
        let s = fold_settings_form(&self.core.settings, &form, self.core.refresh_hz());
        if s == self.core.settings {
            return;
        }
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::SettingsEdited {
                settings: Some(Box::new(s)),
                keymap: None,
            },
        ));
    }

    // ---- The Quick Sort tab (task #136) -------------------------------------------

    /// A slot's destination folder, or `""` when unconfigured (the key does nothing).
    fn quick_sort_slot_folder(&self, i: usize) -> String {
        self.core
            .settings
            .quick_sort
            .get(i)
            .and_then(|s| s.folder.as_ref())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The user's own name for the slot, or `""` (the pane then shows the folder's name —
    /// the same fallback `QuickSortSlot::display_label` applies at press time).
    fn quick_sort_slot_label(&self, i: usize) -> String {
        self.core
            .settings
            .quick_sort
            .get(i)
            .map(|s| s.label.clone())
            .unwrap_or_default()
    }

    /// What moving or copying the selected photos is called, on a button and in the menu.
    fn sort_selected_title(&self, button: bool) -> String {
        let verb = blaze_app_core::quick_sort::selection_verb(&self.core.settings.quick_sort);
        match button {
            true => verb.selection_button().into(),
            false => verb.selection_menu().into(),
        }
    }

    /// `0` = Move, `1` = Copy.
    fn quick_sort_slot_mode(&self, i: usize) -> u8 {
        match self.core.settings.quick_sort.get(i).map(|s| s.mode) {
            Some(blaze_app_core::quick_sort::SortMode::Copy) => 1,
            _ => 0,
        }
    }

    /// The chord currently bound to this slot, or `""` when unbound (slots 15–16 by default).
    fn quick_sort_slot_chord(&self, i: usize) -> String {
        self.core
            .shortcut_for(blaze_app_core::action::Action::QuickSort(i as u8))
    }

    /// One edited slot → settings + the file. Diffs first and **hard no-ops when unchanged**,
    /// exactly like `settings_edited` / `set_forced_subtitles`: the pane echoes every slot back
    /// on open, and sixteen echoes must not each rewrite `settings.toml`.
    fn quick_sort_set_slot(&mut self, i: usize, folder: String, label: String, mode: u8) {
        let Some(existing) = self.core.settings.quick_sort.get(i) else {
            return;
        };
        let next = blaze_app_core::quick_sort::QuickSortSlot {
            folder: (!folder.is_empty()).then(|| std::path::PathBuf::from(folder)),
            label,
            mode: if mode == 1 {
                blaze_app_core::quick_sort::SortMode::Copy
            } else {
                blaze_app_core::quick_sort::SortMode::Move
            },
        };
        if *existing == next {
            return;
        }
        let mut s = self.core.settings.clone();
        s.quick_sort[i] = next;
        self.push_settings(s);
    }

    /// Settings ▸ Quick Sort ▸ Clear All.
    fn quick_sort_clear_all(&mut self) {
        let cleared = blaze_app_core::quick_sort::cleared_slots();
        if self.core.settings.quick_sort == cleared {
            return;
        }
        let mut s = self.core.settings.clone();
        s.quick_sort = cleared;
        self.push_settings(s);
    }

    /// Route an edited `Settings` through the one path every preference takes, so
    /// `apply_settings` stays the single place a preference reaches both the engine and the
    /// file (and so `persist_prefs` still gates the write in tests).
    fn push_settings(&mut self, s: blaze_app_core::settings::Settings) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::SettingsEdited {
                settings: Some(Box::new(s)),
                keymap: None,
            },
        ));
    }

    // ---- Video settings, subtitles (task #90.4) -------------------------------------------

    /// The saved style, for the pane to open on.
    fn subtitle_style_form(&self) -> ffi::SubtitleStyleFfi {
        subtitle_style_to_form(&self.core.settings.subtitle_style)
    }

    /// Settings ▸ Playback ▸ Subtitles ▸ "Always show forced subtitles" (task #99), for the pane to
    /// open on.
    ///
    /// Its own pair rather than a field on `SubtitleStyleFfi`: it is **behaviour, not
    /// style**, so it must not ride the style form — that form feeds the live preview
    /// swatch, and a bool that changes nothing about how text *looks* has no business
    /// invalidating it.
    fn forced_subtitles(&self) -> bool {
        self.core.settings.forced_subtitles
    }

    /// Toggled → settings + the live engine.
    ///
    /// Diffs first and **hard no-ops when unchanged**, exactly like `subtitle_style_edited`:
    /// the pane echoes its state back on open, and that echo must never reach the disk.
    /// Routed through `DialogResolved` so `apply_settings` stays the one place a preference
    /// reaches both the engine and the file.
    fn set_forced_subtitles(&mut self, on: bool) {
        if on == self.core.settings.forced_subtitles {
            return;
        }
        self.edit_settings(|s| s.forced_subtitles = on);
    }

    /// What's said is shown by itself where there are no subtitles (task #305). `transcription_offered`: there's an
    /// engine for it on this Mac.
    fn automatic_transcription(&self) -> bool {
        self.core.settings.automatic_transcription
    }

    fn transcription_offered(&self) -> bool {
        self.core.transcription_available()
    }

    /// As with the forced ones: the pane's echo of the same value changes nothing.
    fn set_automatic_transcription(&mut self, on: bool) {
        if on != self.core.settings.automatic_transcription {
            self.edit_settings(|s| s.automatic_transcription = on);
        }
    }

    fn edit_settings(&mut self, edit: impl FnOnce(&mut blaze_app_core::settings::Settings)) {
        self.core.now = Instant::now();
        let mut s = self.core.settings.clone();
        edit(&mut s);
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::SettingsEdited {
                settings: Some(Box::new(s)),
                keymap: None,
            },
        ));
    }

    /// An edited style → settings + the live engine.
    ///
    /// Diffs first and **hard no-ops when unchanged**, exactly like `settings_edited`:
    /// the pane echoes its form back on open, and that echo must never reach the disk.
    fn subtitle_style_edited(&mut self, form: ffi::SubtitleStyleFfi) {
        self.core.now = Instant::now();
        let style = fold_subtitle_style_form(&self.core.settings.subtitle_style, &form).clamped();
        if style == self.core.settings.subtitle_style {
            return;
        }
        let mut s = self.core.settings.clone();
        s.subtitle_style = style;
        // Through the same DialogResolved path as every other settings edit, so `apply_settings`
        // is the one place a style reaches the engine and the disk.
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::SettingsEdited {
                settings: Some(Box::new(s)),
                keymap: None,
            },
        ));
    }

    /// The live preview swatch. See the bridge declaration.
    fn subtitle_preview_rgba(&mut self, form: ffi::SubtitleStyleFfi, w: u32, h: u32) -> Vec<u8> {
        // The user's real letterbox colour for the current theme, so the bars match what
        // they will actually see behind a film rather than an invented black.
        let dark = self.core.effective_dark();
        let letterbox = self.core.settings.letterbox_for(dark);
        // Clamped, not raw: a draft mid-drag is bounded by the sliders anyway, but a
        // hand-edited config could have reached the pane.
        let style = fold_subtitle_style_form(&self.core.settings.subtitle_style, &form).clamped();
        let Some(raster) = self.core.subtitles.rasterizer_mut() else {
            return Vec::new(); // the font worker hasn't landed; the pane shows a placeholder
        };
        blaze_app_core::subtitle_preview::render_preview(raster, &style, w, h, letterbox)
    }

    /// Has the font system landed? Also *starts* it — opening the Video tab is the
    /// trigger, so the 261 ms is spent while the user is reading the pane rather than on
    /// the first cue of a film.
    fn subtitle_preview_ready(&mut self) -> bool {
        self.core.subtitles.rasterizer_mut().is_some()
    }

    // ---- The Shortcuts editor (NS2.6): a Rust-side draft keymap edited through
    // per-gesture calls, mirroring the egui Shortcuts tab exactly (same
    // `EDITOR_GROUPS`, two slots, steal-with-note, reset). The host renders rows and
    // captures chords (an AppKit local event monitor + the KeyMap Carbon table); every
    // edit lands here so the model/steal semantics can't drift between shells.

    /// Start (or restart) editing: draft = the live keymap. Call when the Settings
    /// window opens; each edit gesture then lands via `keymap_commit` (auto-save)
    /// and closing the window drops the draft.
    fn keymap_begin_edit(&mut self) {
        self.keymap_draft = Some(self.core.keymap.clone());
        self.keymap_dirty = false;
        self.keymap_note.clear();
    }

    /// The editor's section count (the shared `EDITOR_GROUPS` shape).
    fn keymap_group_count(&self) -> usize {
        blaze_app_core::keymap::EDITOR_GROUPS.len()
    }

    fn keymap_group_title(&self, group: usize) -> String {
        blaze_app_core::keymap::EDITOR_GROUPS
            .get(group)
            .map(|(t, _)| t.to_string())
            .unwrap_or_default()
    }

    fn keymap_group_len(&self, group: usize) -> usize {
        blaze_app_core::keymap::EDITOR_GROUPS
            .get(group)
            .map(|(_, a)| a.len())
            .unwrap_or(0)
    }

    /// The stable action id at (group, index) — the currency the edit calls take.
    fn keymap_action_id(&self, group: usize, index: usize) -> String {
        blaze_app_core::keymap::EDITOR_GROUPS
            .get(group)
            .and_then(|(_, a)| a.get(index))
            .map(|a| a.id().to_string())
            .unwrap_or_default()
    }

    fn keymap_action_label(&self, group: usize, index: usize) -> String {
        blaze_app_core::keymap::EDITOR_GROUPS
            .get(group)
            .and_then(|(_, a)| a.get(index))
            .map(|a| a.label().to_string())
            .unwrap_or_default()
    }

    /// The chord in `slot` (0 primary / 1 secondary) of `action_id`, as macOS glyphs
    /// (`⌃⇧ R`, `→`, "" = unbound; the editor style, so Esc shows ⎋) — read from the
    /// draft while editing.
    fn keymap_slot_display(&self, action_id: &str, slot: usize) -> String {
        let Some(action) = Action::from_id(action_id) else {
            return String::new();
        };
        let map = self.keymap_draft.as_ref().unwrap_or(&self.core.keymap);
        map.slot(action, slot)
            .map(|c| c.mac_symbol_editor())
            .unwrap_or_default()
    }

    /// The shortcut badge a menu item for `action_id` shows right now, as macOS glyphs
    /// ("" = none). Context-aware ([`Keymap::menu_hint`], task #142): while
    /// `space_toggles_video`, Next shows ⇧Space and Play/Pause shows Space. Takes the flag
    /// from the last `SetMenuState` rather than reading it live, so the badges always agree
    /// with the rest of the menu the shell just applied. Same keymap source as
    /// `keymap_slot_display` (the draft while editing).
    ///
    /// [`Keymap::menu_hint`]: blaze_app_core::keymap::Keymap::menu_hint
    fn menu_hint_display(&self, action_id: &str, space_toggles_video: bool) -> String {
        let Some(action) = Action::from_id(action_id) else {
            return String::new();
        };
        let map = self.keymap_draft.as_ref().unwrap_or(&self.core.keymap);
        map.menu_hint(action, space_toggles_video)
            .map(|c| c.in_a_menu(c.mac_symbol_editor()))
            .unwrap_or_default()
    }

    /// The macOS menu bar's own accelerator for this action ("" = none) — the Shortcuts
    /// editor shows it as a read-only hint beside the editable slots. ⌘-chords live in
    /// the menu (not the keymap: its defaults keep real-Ctrl chords), so without this
    /// the editor implies the ⌃ alternate is the only shortcut when e.g. ⌘C also copies.
    fn keymap_menu_chord(&self, action_id: &str) -> String {
        Action::from_id(action_id)
            .and_then(blaze_app_core::keymap::macos_menu_chord)
            .map(|c| c.mac_symbol_editor())
            .unwrap_or_default()
    }

    /// A captured chord for `slot` of `action_id` (key = a `BlazeKey::from_name` name from
    /// the host's Carbon table). Steals the chord from any prior owner — the note
    /// ("Moved ⌘C from Copy Image") lands in `keymap_last_note`. Returns false for a
    /// key the keymap can't express (the host stays armed and waits, egui parity).
    #[allow(clippy::too_many_arguments)]
    fn keymap_capture(
        &mut self,
        action_id: &str,
        slot: usize,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        logo: bool,
    ) -> bool {
        let (Some(action), Some(key)) = (Action::from_id(action_id), BlazeKey::from_name(key))
        else {
            return false;
        };
        let Some(draft) = self.keymap_draft.as_mut() else {
            return false;
        };
        let chord = blaze_app_core::keymap::KeyChord::new(key, ctrl, shift, alt, logo);
        let stolen = draft.set_slot(action, slot, chord);
        self.keymap_dirty = true;
        self.keymap_note = stolen
            .map(|a| {
                format!(
                    "Moved {} from \u{201c}{}\u{201d}",
                    chord.mac_symbol_editor(),
                    a.label()
                )
            })
            .unwrap_or_default();
        true
    }

    /// The transient "moved from …" note from the last capture ("" = none).
    fn keymap_last_note(&self) -> String {
        self.keymap_note.clone()
    }

    fn keymap_clear_slot(&mut self, action_id: &str, slot: usize) {
        let Some(action) = Action::from_id(action_id) else {
            return;
        };
        if let Some(draft) = self.keymap_draft.as_mut() {
            draft.clear_slot(action, slot);
            self.keymap_dirty = true;
            self.keymap_note.clear();
        }
    }

    fn keymap_reset_defaults(&mut self) {
        if let Some(draft) = self.keymap_draft.as_mut() {
            draft.reset_to_defaults();
            self.keymap_dirty = true;
            self.keymap_note.clear();
        }
    }

    fn keymap_is_dirty(&self) -> bool {
        self.keymap_dirty
    }

    /// Commit the Shortcuts draft live (auto-save): when a binding actually changed,
    /// apply + persist the draft as the live keymap (`SettingsEdited`, window stays
    /// open). The draft itself stays put so further edits continue from it; the
    /// not-dirty case is a hard no-op (never touches keymap.toml). The draft edits
    /// themselves stay pure — the host calls this after each successful gesture.
    fn keymap_commit(&mut self) {
        if !self.keymap_dirty {
            return;
        }
        let Some(km) = self.keymap_draft.clone() else {
            return;
        };
        self.keymap_dirty = false;
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::DialogResolved(
            contract::DialogResult::SettingsEdited {
                settings: None,
                keymap: Some(km),
            },
        ));
    }

    /// Prompt for an archive's password (or re-prompt after a wrong one) — the winit
    /// shell's `prompt_archive_password` mirrored. Remembers `path` so a submitted entry
    /// re-opens it; a retry sets the inline error (the host re-shows the same sheet in
    /// place — state-driven SwiftUI makes winit's promote-in-place dance implicit).
    fn prompt_archive_password(&mut self, path: PathBuf, wrong: bool) {
        // `password_archive` is set by the core's NeedPassword transition; this only dresses
        // the sheet.
        // The core says authoritatively whether this was a retry. Do NOT also require that the
        // Password sheet is currently up, which is what this used to do: for any archive that
        // goes through the Loading sheet (.7z, tar, an auto-try) `shown_dialog` is already
        // `Loading` by the time the wrong password comes back, so the error was suppressed and
        // the user just saw the field silently clear. Only the synchronous-ZIP path ever showed
        // it. The winit shell had the identical bug (owner-found, 2026-07-20).
        self.password_error = if wrong {
            "Incorrect password. Please try again.".to_string()
        } else {
            String::new()
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("this archive");
        // Two lines: the lead on one, the (possibly long) file name on its own.
        self.dialog_message = format!("Enter the password for\n\u{201c}{name}\u{201d}");
        self.core.effects.push(contract::CoreEffect::ShowDialog(
            contract::DialogKind::Password,
        ));
    }

    /// Push a `CloseDialog` (so the host dismisses its sheet) only when the shown dialog is
    /// one of `kinds` — the winit shell's kind-guarded closes (`close_scanning_dialog`, the
    /// archive success's loading/password close) so an unrelated dialog is never stolen.
    fn close_dialog_kinds(&mut self, kinds: &[contract::DialogKind]) {
        if self.shown_dialog.is_some_and(|k| kinds.contains(&k)) {
            self.core.effects.push(contract::CoreEffect::CloseDialog);
        }
    }

    /// A physical key went down. `key` is a [`BlazeKey`] name accepted by `BlazeKey::from_name`
    /// (e.g. `"Space"`, `"Escape"`, `"Right"`, `"C"` — NOT winit's `"ArrowRight"`/`"KeyC"`
    /// spellings) — the Swift host maps `NSEvent` → this name (the input-adapter job, NS1).
    /// Unknown names are ignored. OS auto-repeat is passed via `is_repeat` (named to dodge
    /// the Swift keyword `repeat` — swift-bridge gotcha #4: a Rust param named after a Swift
    /// keyword generates Swift glue that doesn't compile); the core drops repeats for held
    /// actions, exactly as the winit shell does.
    fn key_down(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        alt: bool,
        logo: bool,
        is_repeat: bool,
    ) {
        // The FFI is host/shell code, so it stamps the clock (the core never reads it — NS0).
        self.core.now = Instant::now();
        if let Some(key) = BlazeKey::from_name(key) {
            self.core.handle(CoreEvent::KeyDown {
                key,
                mods: Modifiers {
                    ctrl,
                    shift,
                    alt,
                    logo,
                },
                repeat: is_repeat,
            });
        }
    }

    /// Which key a press counts as for the shortcuts (task #343, `blaze_app_core::shortcut_key`),
    /// noted until the key is let go. `position` is the key's place as the host's table names it,
    /// `printed` what the key prints without Shift (empty for a dead key), `command` whether ⌘ or
    /// ⌃ is held. The host hands the answer to `key_down` and uses it for its own questions.
    /// A name the keymap doesn't know comes back as it is.
    fn key_pressed(
        &mut self,
        position: &str,
        printed: &str,
        command: bool,
        is_repeat: bool,
    ) -> String {
        let Some(at) = BlazeKey::from_name(position) else {
            return position.to_string();
        };
        self.pressed_keys
            .press(at, one_char(printed), command, is_repeat)
            .as_str()
            .to_string()
    }

    /// The key at `position` was let go: the name it was pressed with, for `key_up`.
    fn key_released(&mut self, position: &str) -> String {
        match BlazeKey::from_name(position) {
            Some(at) => self.pressed_keys.release(at).as_str().to_string(),
            None => position.to_string(),
        }
    }

    /// A physical key was released.
    fn key_up(&mut self, key: &str) {
        self.core.now = Instant::now();
        if let Some(key) = BlazeKey::from_name(key) {
            self.core.handle(CoreEvent::KeyUp { key });
        }
    }

    /// Whether the keymap binds this chord — the host's "did the core just take this key?"
    /// question, asked so it knows whether to **consume** the event.
    ///
    /// It exists for ⌘ chords. The host forwards those to AppKit rather than eating them,
    /// or the menu's own ⌘O / ⌘Q / ⌘, would never fire — but an unmatched ⌘ chord that
    /// reaches the responder chain is answered with a **beep**, and since ⌘↓ (Open — the
    /// Finder chord, task #105) is bound in the keymap and *not* in any menu, it would act
    /// and beep. Asking here keeps the rule where the bindings are: the host consumes what
    /// the core claims and passes on what it doesn't, without naming a single chord.
    ///
    /// Pure: a keymap lookup, no dispatch, no clock. Repeat is not a factor — an OS
    /// auto-repeat is still a key the core owns, it just declines to act on it.
    fn key_is_bound(&self, key: &str, ctrl: bool, shift: bool, alt: bool, logo: bool) -> bool {
        BlazeKey::from_name(key).is_some_and(|k| {
            let mods = Modifiers {
                ctrl,
                shift,
                alt,
                logo,
            };
            self.core.keymap.action_for(&mods.chord_with(k)).is_some()
        })
    }

    /// Whether this chord does its work although somebody is typing in a text field: it exports, or puts Browse away, which has such
    /// a field itself. Every other ⌘ chord is the text's there, whatever it's bound to: Delete Selected, for one.
    fn key_passes_text(&self, key: &str, ctrl: bool, shift: bool, alt: bool, logo: bool) -> bool {
        let mods = Modifiers {
            ctrl,
            shift,
            alt,
            logo,
        };
        let chord = BlazeKey::from_name(key).map(|k| mods.chord_with(k));
        match chord.and_then(|c| self.core.keymap.action_for(&c)) {
            Some(action) => matches!(
                action,
                Action::Export
                    | Action::ExportMode
                    | Action::Browse
                    | Action::BrowseGrid
                    | Action::BrowseList
                    | Action::GoToFolder
            ),
            // ⇧⌘E is the menu's.
            None => {
                let menu = blaze_app_core::keymap::macos_menu_chord(Action::Export);
                chord.is_some() && chord == menu
            }
        }
    }

    fn copy_folder_path(&mut self, folder: &str) {
        self.core.now = Instant::now();
        self.core.copy_folder_path(std::path::Path::new(folder));
    }

    /// The window lost key focus — the core clears held keys (the focus-loss release net).
    fn focus_lost(&mut self) {
        self.core.now = Instant::now();
        // The releases of what's held now go to whoever has the keyboard next.
        self.pressed_keys.clear();
        self.core.handle(CoreEvent::FocusLost);
    }

    /// The effective macOS appearance changed (or its initial value at attach) — the
    /// host reports it from `viewDidChangeEffectiveAppearance`; the core re-resolves
    /// the Appearance preference (#46) and re-themes the HUD + letterbox on a flip.
    fn os_theme_changed(&mut self, dark: bool) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::OsThemeChanged { dark });
    }

    /// A frame / idle tick: drives held-key pacing, slideshow dwell, prefetch, and animation.
    /// The host calls this each frame it draws and on the scheduled wake deadlines returned
    /// via `SetWake` (a `MTKViewDelegate.draw(in:)` + timer, per the plan). Like the winit
    /// `about_to_wait`, the shell's flow-polling runs first: finished scan/archive workers
    /// feed their results into the core before the tick evaluates pacing/prefetch.
    fn tick(&mut self) {
        self.waker.heard();
        self.core.now = Instant::now();
        self.poll_photos_question();
        self.poll_dir_scan();
        self.poll_archive_load();
        self.core.handle(CoreEvent::Tick(self.core.now));
        self.apply_menu_state();
    }

    /// Mirror the live menu check/enabled state — the winit shell's `apply_menu_state`,
    /// which pushes `SetMenuState` per tick when something changed. This was MISSING on
    /// this host: nothing ever produced the effect, so the Swift menu bar sat on
    /// `MenuState::default()` forever — Save Rotation permanently disabled (the
    /// owner-reported "not implemented"), stale checkmarks everywhere. Compare-gated:
    /// nothing is pushed when nothing moved.
    fn apply_menu_state(&mut self) {
        let mut next = AppCore::menu_state_from(
            self.core.view.mode,
            self.core.info_line,
            self.core.panels,
            self.core.folder_tree_open,
            self.core.recursive,
            !self.core.windowed, // `windowed` is the inverse of the fullscreen checkbox
            self.core.slideshow.on,
            // Effective, not raw: a `--mute` launch override must show as a checked
            // menu item (the winit shell passes `effective_mute()` here too).
            self.core.effective_mute(),
            self.core.subtitles_on(),
            self.core.can_save_rotation(),
            self.core.can_reveal(),
            self.core.can_modify_file(),
            self.core.dir_scan.is_some(),
            self.core
                .undo_stack
                .last()
                .map(blaze_app_core::UndoAction::menu_label),
            false, // native (Spaces) fullscreen: AppKit manages that item's title itself
            self.core.displayed_item,
            self.core.compare_pin,
        );
        next.trashed = self.core.delete_trashed_words();
        // File ▸ Export… (task #89): set here, like `space_toggles_video`.
        next.export_enabled = self.core.export_menu_enabled();
        next.hide_panels_enabled |= self.core.bar_stays();
        next.reveal_last_export_enabled = self.core.export.last_export.is_some();
        // Show Archives (task #104) is a setting, defaulted off by the pure choke point, so
        // override it here the way the winit shell does (`current_menu_state`).
        let next = contract::MenuState {
            show_archives: self.core.settings.show_archives,
            show_audio: self.core.settings.show_audio,
            viewed: self.core.viewed_kinds().0,
            code_by_folder: self.core.viewed_kinds().1,
            play_folder: self.core.settings.play_folder,
            go_to_page_enabled: self.core.pdf_page_count() > 1 || self.core.can_go_to_date(),
            // Live video owns the Next keys (task #94): shows Playback ▸ Skip to Next Item
            // and swaps the Next / Play/Pause shortcut badges (task #142).
            space_toggles_video: self.core.space_toggles_video(),
            // View ▸ Export Mode and what `[` / `]` mean in it (task #89).
            export_mode: self.core.export_menu().0,
            step_keys: self.core.export_menu().1,
            selection: self.core.selection_state(),
            ..next
        };
        let interval = self.core.slideshow.interval;
        let before = std::mem::replace(&mut self.last_slide_interval, interval);
        if self.last_menu_state == next && before == interval {
            return;
        }
        self.core
            .effects
            .push(contract::CoreEffect::SetMenuState(next));
    }

    /// Attach the host's **retained `CAMetalLayer`** (passed as its raw pointer bits — the
    /// slice of NS1 item 2) and stand the wgpu renderer up on it: create the surface, route
    /// the real size through the standard `Resized` path, and — on an empty deck — show the
    /// blank letterbox + the "Press O to open" hint exactly like the winit shell's
    /// `resumed()`. The host then pokes the layer's EDR colorspace (see `wants_edr`) and
    /// calls `render`.
    ///
    /// Safety contract (upheld by the Swift host; see `WgpuRenderer::new_from_ca_layer`):
    /// the layer is valid + retained and outlives the renderer (`detach_layer` runs before
    /// the view/layer dies), and every call happens on the main actor.
    fn attach_layer(&mut self, layer_ptr: usize, width: u32, height: u32, scale: f32) {
        self.core.now = Instant::now();
        // Viewport + fit first (through the standard path; renderer is still None so the
        // swapchain half no-ops) so the initial decode-to-fit below uses the real size.
        self.core.handle(CoreEvent::Resized {
            width,
            height,
            scale,
        });
        // Decode the first image (or the test pattern / blank) at the display size —
        // the same synchronous preview-first path the winit `resumed` uses.
        let (rgba, iw, ih, color, hdr, peak, title) = self.core.initial_image();
        // SAFETY: the host passes a valid retained CAMetalLayer and guarantees the
        // lifetime + main-thread rules (documented on `new_from_ca_layer`).
        let mut renderer = unsafe {
            blaze_render::WgpuRenderer::new_from_ca_layer(
                layer_ptr as *mut std::ffi::c_void,
                width,
                height,
                &rgba,
                iw,
                ih,
                color,
                hdr,
                peak,
            )
        };
        // The resolved theme's fill (#46) — the host reports the OS appearance just
        // before attaching, so System resolves against the real desktop theme here.
        renderer.set_letterbox(self.core.effective_letterbox());
        // Size the resident ring to the display and start filling it — navigation is a
        // rebind into this ring, never a decode (mirrors the winit `resumed`).
        let cap = engine::ring_capacity(self.core.slot_bytes_estimate());
        self.core.ring = ResidentRing::new_with_budget(cap, engine::RING_BUDGET_BYTES);
        renderer.reserve_ring(cap, width.max(1), height.max(1));
        let (ahead, behind) = engine::window_for_capacity(cap);
        self.core.ahead = ahead;
        self.core.behind = behind;
        self.core.displayed_item = self.core.playlist.current();
        self.core.target_item = self.core.playlist.current();
        self.core.last_present = Some(Instant::now());
        self.core.renderer = Some(Box::new(renderer));
        // Retint the HUD compositor for the resolved theme (#46) — it defaults to
        // dark; a light desktop / forced-Light preference re-themes it here, before
        // any overlay bitmap is built.
        self.core.refresh_theme();
        self.core
            .effects
            .push(contract::CoreEffect::SetTitle(title));
        self.core.request_prefetch();
        // Nothing to show, or not yet: blank letterbox.
        if self.core.current.is_none() {
            if let Some(r) = self.core.renderer.as_mut() {
                r.clear_image();
            }
        }
        // Empty deck (bare launch): the Open File / Open Folder call to action.
        // `show_open_hint` signals the native welcome surface (native_open, task #54); the
        // host presents it as a SwiftUI view.
        if self.core.playlist.current().is_none() {
            self.core.show_open_hint();
        }
    }

    /// Drop the renderer (and its wgpu surface). The host MUST call this before the
    /// hosting view/layer is destroyed — the other half of the layer-lifetime contract.
    fn detach_layer(&mut self) {
        self.core.renderer = None;
    }

    /// The surface resized (or moved to a display with a different backing scale):
    /// `width`×`height` in physical pixels. The host calls `render` afterwards.
    fn resized(&mut self, width: u32, height: u32, scale: f32) {
        self.core.now = Instant::now();
        self.core.handle(CoreEvent::Resized {
            width,
            height,
            scale,
        });
    }

    /// Draw a frame into the attached layer. No-op when no layer is attached.
    /// Routes through `AppCore::draw` (not the renderer directly) so a frame the
    /// surface DROPS (Lost/Outdated/Timeout — routine mid resize/fullscreen churn)
    /// sets `redraw_pending` and gets retried by the tick loop, instead of leaving
    /// the stale frame composited forever (the "unfilled background" bug, 2026-07-04).
    fn render(&mut self) {
        if self.core.renderer.is_some() {
            self.core.draw();
        }
    }

    /// Whether the surface came up fp16 scRGB (HDR/wide-gamut capable) — when true the
    /// host must set the layer's colorspace to extended-linear-sRGB + enable EDR (the
    /// macOS layer poke `blaze-app/src/hdr_surface.rs` does on the winit target; the host
    /// owns the layer here) and report the panel headroom via `set_edr_headroom`.
    fn wants_edr(&self) -> bool {
        self.core
            .renderer
            .as_ref()
            .and_then(|r| r.hdr_surface_wants_edr())
            .is_some()
    }

    /// Reduce Motion was switched on in System Settings, or off: blinking text in scene art
    /// stands still with it on (task #173). Told at the start and whenever it changes.
    fn set_reduce_motion(&mut self, reduce: bool) {
        self.core.set_reduce_motion(reduce);
    }

    /// The display's EDR headroom (max EDR color component value; ≥ 1.0) for the
    /// highlight roll-off — macOS hard-clips above it (unlike Windows' DWM tone-map).
    fn set_edr_headroom(&mut self, headroom: f32) {
        if let Some(r) = self.core.renderer.as_mut() {
            r.set_edr_headroom(headroom);
            // Repaint an idle photo or paused video on the upcoming tick.
            // Attach/resize already draw immediately and consume this flag.
            self.core.redraw_pending = true;
        }
    }

    /// Pull the next effect the core produced, or `None` when the queue is drained — the host
    /// loops this on the main actor after each event/tick (`while let e = next_effect() { … }`).
    /// The **shell-internal effects are intercepted here** and never surface to Swift: the
    /// `Begin*`/`Cancel*` scan+archive flow runs on this crate's worker threads (the winit
    /// shell's drain does the same). Everything not yet bridged arrives as
    /// [`ffi::CoreEffectFfi::Other`].
    ///
    /// Pull-style rather than `-> Vec<CoreEffectFfi>` (swift-bridge gotcha #3): 0.1.59
    /// generates the *Rust* half of a `Vec<transparent enum>` return but not the Swift-side
    /// `Vectorizable` conformance or the `Vec_…` C shims, so the generated Swift doesn't
    /// compile. `Option<transparent enum>` is fully supported — and a handful of nanosecond
    /// FFI calls per event is free anyway.
    fn next_effect(&mut self) -> Option<ffi::CoreEffectFfi> {
        use contract::CoreEffect as C;
        // Intercepted effects can enqueue follow-ups (a sync zip open resolves inline →
        // `ArchiveResolved` → more effects); re-reading the queue each pass keeps this the
        // same loop-until-quiescent shape as the winit drain.
        while !self.core.effects.is_empty() {
            match self.core.effects.remove(0) {
                C::BeginDirScan {
                    source,
                    cursor,
                    remember_folder,
                } => self.begin_dir_scan(source, cursor, remember_folder),
                C::BeginArchiveOpen { path, password } => self.begin_archive_open(path, password),
                C::OpenPhotosLibrary => {
                    if let Some(dialog) = self.open_photos_library() {
                        return Some(ffi::CoreEffectFfi::ShowDialog(dialog.to_string()));
                    }
                }
                C::CancelScan => self.cancel_dir_scan(),
                C::CancelArchiveLoad => self.cancel_archive_load(),
                // #131 A.3: the permanent-delete confirm. The core has already flushed any
                // pending delete-advance, refused an archive entry, and armed
                // `pending_confirm_delete` before emitting this — so this arm only *renders*
                // the native sheet (composes the question, tracks shown state) and surfaces
                // ShowDialog("confirm"). Yes routes back through `ConfirmAnswered(true)`.
                // (A.1/A.2 — Recursive/ShowArchives/CancelScan — now run entirely inside the
                // core dispatch; they no longer round-trip through a ShellFlowAction here.)
                C::ShowDeleteConfirm {
                    name,
                    to_trash: true,
                    ..
                } => {
                    self.dialog_message =
                        format!("Are you sure you want to move {name} to the Trash?");
                    (self.confirm_to_trash, self.confirm_trashed) = (true, false);
                    self.shown_dialog = Some(contract::DialogKind::Confirm);
                    self.core.dialog_open = true;
                    return Some(map_effect(C::ShowDialog(contract::DialogKind::Confirm)));
                }
                C::ShowDeleteTrashed { title, text } => {
                    (self.confirm_to_trash, self.confirm_trashed) = (false, true);
                    self.dialog_message = format!("{title}\n{text}");
                    self.shown_dialog = Some(contract::DialogKind::Confirm);
                    self.core.dialog_open = true;
                    return Some(map_effect(C::ShowDialog(contract::DialogKind::Confirm)));
                }
                C::ShowDeleteConfirm {
                    name,
                    many,
                    no_trash,
                    ..
                } => {
                    (self.confirm_to_trash, self.confirm_trashed) = (false, false);
                    // Finder's exact delete-immediately wording (owner request): headline on
                    // the first line, the informative sentence after the newline — the host
                    // splits them into NSAlert's messageText/informativeText.
                    let (what, these) = match many {
                        true => (name, "These items"),
                        false => (format!("\u{201c}{name}\u{201d}"), "This item"),
                    };
                    self.dialog_message = match no_trash {
                        // Nobody has asked for that, so it says why.
                        true => format!(
                            "{}\nYou can\u{2019}t undo this action.",
                            blaze_app_core::batch::not_to_trash(&what, many)
                        ),
                        false => format!(
                            "Are you sure you want to delete {what}?\n\
                             {these} will be deleted immediately. You can\u{2019}t undo this action."
                        ),
                    };
                    self.shown_dialog = Some(contract::DialogKind::Confirm);
                    self.core.dialog_open = true;
                    return Some(map_effect(C::ShowDialog(contract::DialogKind::Confirm)));
                }
                C::ShowQuitPrompt { message } => {
                    self.dialog_message = message;
                    self.shown_dialog = Some(contract::DialogKind::QuitPrompt);
                    self.core.dialog_open = true;
                    return Some(map_effect(C::ShowDialog(contract::DialogKind::QuitPrompt)));
                }
                C::ShowRenameQuestion { title, text } => {
                    let kind = contract::DialogKind::RenameQuestion;
                    self.dialog_message = format!("{title}\n{text}");
                    self.shown_dialog = Some(kind);
                    self.core.dialog_open = true;
                    return Some(map_effect(C::ShowDialog(kind)));
                }
                C::ShowRenameInterrupted { title, text } => {
                    let kind = contract::DialogKind::RenameInterrupted;
                    self.dialog_message = format!("{title}\n{text}");
                    self.shown_dialog = Some(kind);
                    self.core.dialog_open = true;
                    return Some(map_effect(C::ShowDialog(kind)));
                }
                C::ShowLoseSelection { message } => {
                    let kind = contract::DialogKind::LoseSelection;
                    if self.shown_dialog == Some(kind) && self.core.dialog_open {
                        continue; // it's on screen
                    }
                    self.dialog_message = message;
                    self.shown_dialog = Some(kind);
                    self.core.dialog_open = true;
                    return Some(map_effect(C::ShowDialog(kind)));
                }
                // Track what's shown (the winit shell's `self.dialog.kind()` mirror) and
                // keep the core's `dialog_open` in sync — it pauses the slideshow while a
                // dialog is up. About is the standalone NSApp panel, not tracked.
                C::ShowDialog(kind) => {
                    if kind == contract::DialogKind::CopyPrompt {
                        self.dialog_message = blaze_app_core::frame_capture::COPY_PROMPT.join("\n");
                    }
                    // Renaming many has a window of its own, which holds nothing up.
                    let window = [
                        contract::DialogKind::About,
                        contract::DialogKind::RenameMany,
                    ];
                    if !window.contains(&kind) {
                        self.shown_dialog = Some(kind);
                        self.core.dialog_open = true;
                    }
                    return Some(map_effect(C::ShowDialog(kind)));
                }
                C::CloseDialog => {
                    self.shown_dialog = None;
                    self.core.dialog_open = false;
                    self.password_error.clear();
                    return Some(ffi::CoreEffectFfi::CloseDialog);
                }
                // The image payload can be tens of MB — stash it and surface a bare
                // marker; the host pulls it via the clipboard accessors (gotcha #3).
                C::WriteClipboard(payload) => {
                    self.pending_clipboard = Some(payload);
                    return Some(ffi::CoreEffectFfi::WriteClipboard);
                }
                C::PasteFiles { moving } => {
                    return Some(ffi::CoreEffectFfi::PasteFiles(moving));
                }
                // Same stash pattern: the host pulls the struct via `menu_state()`.
                C::SetMenuState(state) => {
                    self.last_menu_state = state;
                    return Some(ffi::CoreEffectFfi::MenuStateChanged);
                }
                // Session-video audio (task #84 §7, plan §7/1E): stash the container
                // input in the thread-safe global; the host pulls it OFF the main
                // actor via `open_stashed_session_audio(session_id)`. Without ffvideo
                // the arm is unreachable in practice (no session exists on macOS),
                // but stays total via map_effect's fallthrough.
                #[cfg(feature = "ffvideo")]
                C::StartVideoAudio {
                    initial_track,
                    input,
                    session_id,
                    muted,
                } => {
                    let selected = match initial_track {
                        Some(blaze_app_core::video::TrackLocator::FfStream(i)) => Some(i),
                        _ => None,
                    };
                    stash_audio_input(
                        session_id.0,
                        AudioFrom::Film(input),
                        selected,
                        self.core.settings.movie_night_mode,
                    );
                    return Some(ffi::CoreEffectFfi::StartVideoAudio(session_id.0, muted));
                }
                // A song (task #179), the same way. The host has the volume already.
                #[cfg(feature = "ffvideo")]
                C::StartAudio {
                    session_id,
                    input,
                    muted,
                    gain: _,
                    start,
                } => {
                    stash_audio_input(session_id.0, AudioFrom::Song(input), None, false);
                    let start = start.as_secs_f64();
                    return Some(ffi::CoreEffectFfi::StartAudio(session_id.0, muted, start));
                }
                // Sample-buffer video (video-overhaul Phase 3): stash the container
                // input; the host pulls it OFF the main actor via
                // `open_stashed_demux(session_id)` on its serial reader queue, feeding
                // an AVSampleBufferDisplayLayer. Same stash rationale as StartVideoAudio
                // (a `VideoInput` can't cross the bridge). Emitted only on macOS+ffvideo.
                #[cfg(feature = "ffvideo")]
                C::PlaySampleBuffer {
                    input,
                    session_id,
                    muted,
                    start_secs,
                } => {
                    // Stash the same container for BOTH the video demux and the
                    // audio decoder: the presenter opens an owned FFmpeg audio
                    // decoder over it and feeds an AVSampleBufferAudioRenderer under
                    // the video's synchronizer (one clock — Phase 3 §3B/§3C).
                    stash_audio_input(
                        session_id.0,
                        AudioFrom::Film(input.clone()),
                        None,
                        self.core.settings.movie_night_mode,
                    );
                    stash_demux_input(session_id.0, input);
                    return Some(ffi::CoreEffectFfi::PlaySampleBuffer(
                        session_id.0,
                        muted,
                        start_secs,
                    ));
                }
                // A natively-presented panel changed (task #54) — the host calls
                // `help_refresh()` + `help_visible()` and updates its SwiftUI view.
                C::PanelsChanged => return Some(ffi::CoreEffectFfi::PanelsChanged),
                // The F toggle persists the remembered mode + windowed geometry together
                // (the winit shell's `apply_window_mode` twin — task #42's missing save;
                // `settings.window` is already fresh via `note_window_geometry`). Startup
                // restore never passes here (the host calls its setWindowMode directly),
                // so this only fires on a real user toggle. `persist_prefs` keeps unit
                // tests from writing the real settings.toml.
                C::SetWindowMode(mode) => {
                    self.core.geometry_save_at = None;
                    if self.core.persist_prefs {
                        self.core.settings.save();
                    }
                    return Some(map_effect(C::SetWindowMode(mode)));
                }
                // Wipe the session archive-password cache (zeroizing) as the app quits, before
                // the host tears down / may `exit()` (which bypasses `Drop`) — the winit
                // `clear_session_state` analog (session-archive-password-cache). The effect
                // still surfaces so the host runs its own teardown. Both the window-close
                // (`Quit`) and the Esc/keymap (`ShellFlowAction("quit")`) paths pass here.
                C::Quit => {
                    self.core.clear_archive_passwords();
                    // Let a confirmed export land rather than vanish (task #89, review F11).
                    self.core
                        .finish_file_work_for_exit(std::time::Duration::from_secs(4));
                    return Some(map_effect(C::Quit));
                }
                C::ShellFlowAction(Action::Quit) => {
                    self.core.clear_archive_passwords();
                    self.core
                        .finish_file_work_for_exit(std::time::Duration::from_secs(4));
                    return Some(map_effect(C::ShellFlowAction(Action::Quit)));
                }
                other => return Some(map_effect(other)),
            }
        }
        None
    }

    // ---- The shell's Rust half: the scan/archive worker flow (mirrors the winit shell's
    // `begin_*`/`poll_*`, including the Loading/Scanning/Password dialogs those drive —
    // opened by pushing `ShowDialog` with the text stashed in `dialog_message`).

    /// Start a streaming folder walk (`CoreEffect::BeginDirScan`).
    ///
    /// The whole lifecycle — spawn, generation, supersession, cancel, the slow-walk timer —
    /// is `AppCore`'s since task #126 step 1. What is left here is the one genuinely
    /// shell-shaped consequence: a *displaced archive open* still has its worker in this
    /// crate, so this shell performs the cancel.
    ///
    /// ⚠ The cancel is **unconditional**, not driven by `begin_dir_scan`'s `superseded`
    /// return, and that is not an oversight. Until step 2 moves the archive-open worker, it
    /// is *not registered in the core's generation space*, so the core cannot know it exists
    /// and always reports `None`. Wiring the cancel to that return compiled, read correctly,
    /// and silently dropped the cross-type supersession — caught by
    /// `beginning_a_folder_scan_supersedes_an_in_flight_archive_open`, which exists because
    /// missing this cancel is the "door card over a photo" corruption (#109 item 1).
    /// Step 2 replaces this with the `superseded` return, once that return can be true.
    fn begin_dir_scan(&mut self, source: Source, cursor: Cursor, remember_folder: bool) {
        self.core.begin_dir_scan(source, cursor, remember_folder);
    }

    /// Drain the walk's channel into the core each `tick`, then reconcile this shell's chrome.
    ///
    /// The ambient scan pill (④, native top-center) is *state-driven* — it reads
    /// `core.scan_status()` every pump — so there is nothing to reveal here. Only the closes
    /// are acted on, for the Scanning sheet this host can still be showing.
    fn poll_dir_scan(&mut self) {
        let poll = self.core.poll_dir_scan();
        if matches!(poll.dialog, ScanDialogRequest::Close) {
            self.close_dialog_kinds(&[contract::DialogKind::Scanning]);
        }
        // No images: keep whatever is on screen and toast it (③ keep-deck-until-photos),
        // never the old blocking NSAlert.
        if let Some(scanned) = poll.found_no_photos {
            self.core.scan_found_no_photos(&scanned);
        }
    }

    /// Ask the in-flight walk (if any) to stop, and resume normal prefetch.
    fn cancel_dir_scan(&mut self) {
        self.core.cancel_dir_scan();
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
    fn begin_archive_open(&mut self, path: PathBuf, password: Option<SecretString>) {
        match self.core.begin_archive_open(path, password) {
            // Still in flight. The "Opening…" sheet is NOT revealed here — `poll_archive_load`
            // reveals it only once the open outlasts `LOADING_DIALOG_DELAY`. Showing it
            // immediately flashed a spinner for a couple of milliseconds on anything that opens
            // quickly, which reads as a glitch (owner-reported 2026-07-20). Same policy the
            // folder scan has always had.
            blaze_app_core::archive_open::ArchiveOutcome::Pending => {}
            // The synchronous ZIP path already finished — never show a sheet at all.
            done => self.apply_archive_outcome(done),
        }
    }

    /// Pick up a finished background archive open (each `tick`).
    fn poll_archive_load(&mut self) {
        let outcome = self.core.poll_archive_load();
        if matches!(
            outcome,
            blaze_app_core::archive_open::ArchiveOutcome::Pending
        ) && !self.core.archive_loading()
        {
            // Something else was opened, and the archive went without a word (task #322).
            self.close_dialog_kinds(&[contract::DialogKind::Loading]);
        }
        self.apply_archive_outcome(outcome);
        self.reveal_slow_archive_open();
    }

    /// Reveal the determinate "Opening…" + Cancel sheet once the open has been slow enough to
    /// be worth telling the user about — never for a fast one, which would only flash.
    ///
    /// Deliberately not gated on which sheet is up: if the password prompt is still showing, the
    /// same `ShowDialog` replaces its content in place (SwiftUI's state-driven sheet makes
    /// winit's `become_loading` implicit).
    fn reveal_slow_archive_open(&mut self) {
        let Some(status) = self.core.archive_status() else {
            return;
        };
        if !status.slow || self.shown_dialog == Some(contract::DialogKind::Loading) {
            return;
        }
        self.dialog_message = format!("Opening \u{201c}{}\u{201d}\u{2026}", status.name);
        self.core.effects.push(contract::CoreEffect::ShowDialog(
            contract::DialogKind::Loading,
        ));
    }

    /// Reconcile this shell's chrome to an archive-open outcome. The core decided *what*
    /// happened; this decides only what the host shows.
    fn apply_archive_outcome(&mut self, outcome: blaze_app_core::archive_open::ArchiveOutcome) {
        use blaze_app_core::archive_open::ArchiveOutcome as O;
        use contract::DialogKind as K;
        match outcome {
            O::Pending => {}
            O::Opened => self.close_dialog_kinds(&[K::Loading, K::Password]),
            O::NeedPassword { path, wrong } => self.prompt_archive_password(path, wrong),
            // User cancelled, or the operation was superseded: drop quietly, keeping whatever
            // is on screen.
            O::Cancelled => self.close_dialog_kinds(&[K::Loading]),
            O::Failed(e) => {
                self.close_dialog_kinds(&[K::Loading, K::Password]);
                self.report_error(e.user_message());
            }
        }
    }

    /// Ask the in-flight archive open (if any) to stop.
    fn cancel_archive_load(&mut self) {
        self.core.cancel_archive_load();
    }

    fn report_error(&mut self, msg: String) {
        self.core
            .effects
            .push(contract::CoreEffect::ReportError(msg));
    }
}

// ---- The door artwork (task #105) ----------------------------------------------
//
// The zippered-folder asset every archive door draws — in the card, and in the strip's
// archive cells. Blue on macOS to match Finder (manila on Windows, for Explorer); the
// split lives in `engine::door_artwork`, which also decodes it exactly once per process
// and crops it to its content, so a shell's padding means what it says.
//
// **Free functions, pulled once.** Not a `BlazeCore` method and never per pump: these hand
// over ~2.5 MiB of straight-alpha RGBA8, which the host turns into one cached `NSImage`
// for the process. It is a static asset — there is no generation to watch, nothing to
// invalidate, and no reason for it to ride the frame path.

/// A number for the `FILE_ID.DIZ` on an archive's card that's another for another picture,
/// and `0` without one: the core counts them as it draws them. So the card says it every pump
/// for nothing, and the host fetches the pixels only when it changes.
fn diz_id(contents: &blaze_app_core::app_core_impl::archive_look::Contents) -> u64 {
    use blaze_app_core::app_core_impl::archive_look::Contents;
    match contents {
        Contents::Known(inside) => inside.diz.as_ref().map_or(0, |diz| diz.id),
        _ => 0,
    }
}

/// A made-up `FILE_ID.DIZ` for `--pb-door-shot`, which shoots the card without a core: a
/// short one, or a tall one of 16 rows, drawn by the same code as a real one.
fn diz_sample(tall: bool) -> Option<blaze_app_core::scene_art::Diz> {
    let mut file = Vec::new();
    let mut row = |colour: &str, text: &str| {
        file.extend(format!("\x1b[{colour}m{text:^44}\x1b[0m\r\n").bytes());
    };
    if tall {
        // Seven rows of shades and blocks in the six colours, as a pack's logo would be.
        for y in 0..7usize {
            let mut line = Vec::new();
            for x in 0..44usize {
                let colour = [34, 36, 32, 33, 31, 35][(x / 5 + y) % 6];
                let sign = [0xB0u8, 0xB1, 0xB2, 0xDB][(x + 2 * y) % 4];
                line.extend(format!("\x1b[0;{colour}m").bytes());
                line.push(sign);
            }
            line.extend(b"\x1b[0m\r\n");
            file.extend(line);
        }
        let mut row = |colour: &str, text: &str| {
            file.extend(format!("\x1b[{colour}m{text:^44}\x1b[0m\r\n").bytes());
        };
        row("0", "");
        row("1;33", "I C E L A N D   2 0 2 4");
        row("0", "");
        row("0;37", "Three days on the ring road, with the");
        row("0;37", "drone over the glacier on the last one.");
        row("0", "");
        row("1;36", "214 photos - 6 videos - 1.8 GB");
        row("0", "");
        row("1;30", "a made-up pack for a picture of the card");
    } else {
        row("1;36", "+----------------------------------------+");
        row("1;33", "I C E L A N D   2 0 2 4");
        row("0;37", "three days on the ring road");
        row("1;36", "+----------------------------------------+");
        row("0;32", "214 photos - 6 videos - 1.8 GB");
        row("1;30", "a made-up pack for a picture of the card");
        row("1;36", "+----------------------------------------+");
    }
    blaze_app_core::scene_art::diz_from(&file)
}

/// The sample's width in pixels (see [`diz_sample`]).
fn diz_sample_width(tall: bool) -> u32 {
    diz_sample(tall).map_or(0, |diz| diz.width)
}

fn diz_sample_height(tall: bool) -> u32 {
    diz_sample(tall).map_or(0, |diz| diz.height)
}

fn diz_sample_rgba(tall: bool) -> Vec<u8> {
    diz_sample(tall).map_or(Vec::new(), |diz| diz.rgba.as_ref().clone())
}

fn diz_sample_text(tall: bool) -> String {
    diz_sample(tall).map_or(String::new(), |diz| diz.text)
}

/// The door artwork's width in pixels, or `0` if the asset can't be decoded — in which
/// case the host draws a card of text and a button rather than hiding the door.
fn door_art_width() -> u32 {
    blaze_app_core::engine::door_artwork()
        .map(|a| a.width)
        .unwrap_or(0)
}

/// The door artwork's height in pixels, `0` if it can't be decoded (see `door_art_width`).
fn door_art_height() -> u32 {
    blaze_app_core::engine::door_artwork()
        .map(|a| a.height)
        .unwrap_or(0)
}

/// The artwork's **straight-alpha** RGBA8 pixels — the `thumb_rgba` convention, so the
/// `CGImage` wants `.last`, not `.premultipliedLast` (which `subtitle_rgba` uses). Empty
/// if it can't be decoded.
fn door_art_rgba() -> Vec<u8> {
    blaze_app_core::engine::door_artwork()
        .map(|a| a.pixels.clone())
        .unwrap_or_default()
}

// ---- The decode-error placeholder artwork (task #127) --------------------------
//
// The burning-Polaroid asset the "can't display this image" card draws. Same
// decode-once + straight-alpha convention as the door art above; `0`/empty when the
// asset can't be decoded, in which case the card falls back to its SF-symbol glyph.

/// The fire artwork's width in pixels, `0` if the asset can't be decoded.
fn fire_art_width() -> u32 {
    blaze_app_core::engine::decode_error_artwork()
        .map(|a| a.width)
        .unwrap_or(0)
}

/// The fire artwork's height in pixels, `0` if it can't be decoded.
fn fire_art_height() -> u32 {
    blaze_app_core::engine::decode_error_artwork()
        .map(|a| a.height)
        .unwrap_or(0)
}

/// The fire artwork's **straight-alpha** RGBA8 pixels (`.last`, like `door_art_rgba`).
fn fire_art_rgba() -> Vec<u8> {
    blaze_app_core::engine::decode_error_artwork()
        .map(|a| a.pixels.clone())
        .unwrap_or_default()
}

/// The padlock for the cards of what asks for a password, in the same way.
fn padlock_art_width() -> u32 {
    blaze_app_core::engine::padlock_artwork().map_or(0, |a| a.width)
}

fn padlock_art_height() -> u32 {
    blaze_app_core::engine::padlock_artwork().map_or(0, |a| a.height)
}

fn padlock_art_rgba() -> Vec<u8> {
    blaze_app_core::engine::padlock_artwork()
        .map(|a| a.pixels.clone())
        .unwrap_or_default()
}

/// The page of a locked PDF's card, under that padlock.
fn pdf_page_art_width() -> u32 {
    blaze_app_core::engine::pdf_page_artwork().map_or(0, |a| a.width)
}

fn pdf_page_art_height() -> u32 {
    blaze_app_core::engine::pdf_page_artwork().map_or(0, |a| a.height)
}

fn pdf_page_art_rgba() -> Vec<u8> {
    blaze_app_core::engine::pdf_page_artwork()
        .map(|a| a.pixels.clone())
        .unwrap_or_default()
}

/// Whether Finder may move these files, dragged out of Browse: nothing out of a photo library. No drive is asked.
fn files_may_be_moved_away(files: Vec<String>) -> bool {
    AppCore::may_be_moved_away(&files)
}

// ---- The Video tab's subtitle form conversions (task #90.4) -------------------------
//
// Pure and total in both directions, so they are unit-testable on their own.

/// The curated font list's length — see [`blaze_app_core::subtitle::FONT_CHOICES`].
///
/// Indexed accessors rather than a `Vec<String>`: that does not cross back to Swift (the
/// same constraint that shaped the keymap editor).
fn subtitle_font_count() -> usize {
    blaze_app_core::subtitle::FONT_CHOICES.len()
}

/// How many Quick Sort slots the pane should draw (task #136). From the core constant, not a
/// Swift-side literal — raising `SLOT_COUNT` must grow the pane, never leave it a row short.
fn quick_sort_slot_count() -> usize {
    blaze_app_core::quick_sort::SLOT_COUNT
}

/// The font at `i`, or `""` past the end (which the picker reads as the system font, so
/// an out-of-range index degrades to the default rather than panicking across the FFI).
fn subtitle_font_name(i: usize) -> String {
    blaze_app_core::subtitle::FONT_CHOICES
        .get(i)
        .map(|s| s.to_string())
        .unwrap_or_default()
}

// The Settings sliders' bounds. One definition each — these are the very constants
// `SubtitleStyle::clamped` enforces, so the pane and the clamp cannot disagree.

fn subtitle_max_size_pct() -> f32 {
    blaze_app_core::subtitle::MAX_SIZE_PCT
}

fn subtitle_min_picture_scale() -> f32 {
    blaze_app_core::subtitle::MIN_PICTURE_SCALE
}

fn subtitle_max_picture_scale() -> f32 {
    blaze_app_core::subtitle::MAX_PICTURE_SCALE
}

fn subtitle_max_shadow_blur_px() -> f32 {
    blaze_app_core::subtitle::ratio_to_px(blaze_app_core::subtitle::MAX_SHADOW_BLUR_RATIO)
}

fn subtitle_max_shadow_offset_px() -> f32 {
    blaze_app_core::subtitle::ratio_to_px(blaze_app_core::subtitle::MAX_SHADOW_OFFSET_RATIO)
}

fn subtitle_max_line_spacing() -> f32 {
    blaze_app_core::subtitle::MAX_LINE_SPACING
}

/// The shipped defaults — see the bridge declaration for why this is not a Swift constant.
fn subtitle_style_defaults() -> ffi::SubtitleStyleFfi {
    subtitle_style_to_form(&blaze_app_core::subtitle::SubtitleStyle::default())
}

/// [`SubtitleStyle`](blaze_app_core::subtitle::SubtitleStyle) → the flat form.
fn subtitle_style_to_form(s: &blaze_app_core::subtitle::SubtitleStyle) -> ffi::SubtitleStyleFfi {
    use blaze_app_core::subtitle::ratio_to_px;
    // A shadow that is off still carries its last values across, so toggling it off and
    // back on doesn't forget how it was tuned. `Default` supplies them when there has
    // never been one — and they are deliberately *visible* values, so a shadow you switch
    // on appears rather than being an invisible no-op at zero.
    let sh = s.shadow.unwrap_or_default();
    ffi::SubtitleStyleFfi {
        // The FFI cannot carry Option<String>; "" is the system font.
        font_family: s.font_family.clone().unwrap_or_default(),
        size_pct: s.size_pct,
        picture_scale: s.picture_scale,
        color_r: s.color[0],
        color_g: s.color[1],
        color_b: s.color[2],
        opacity: s.opacity,
        outline_px: ratio_to_px(s.outline_ratio),
        outline_r: s.outline_color[0],
        outline_g: s.outline_color[1],
        outline_b: s.outline_color[2],
        outline_a: s.outline_color[3],
        shadow_on: s.shadow.is_some(),
        shadow_dx_px: ratio_to_px(sh.dx_ratio),
        shadow_dy_px: ratio_to_px(sh.dy_ratio),
        shadow_blur_px: ratio_to_px(sh.blur_ratio),
        shadow_r: sh.color[0],
        shadow_g: sh.color[1],
        shadow_b: sh.color[2],
        shadow_a: sh.color[3],
        background_r: s.background[0],
        background_g: s.background[1],
        background_b: s.background[2],
        background_a: s.background[3],
        vertical_offset_pct: s.vertical_offset_pct,
        max_line_pct: s.max_line_pct,
        line_spacing: s.line_spacing,
    }
}

/// Fold an edited style form back onto `base`, preserving the fields the form doesn't
/// expose — the background's corner radius and padding, which are a *look* rather than a
/// preference (owner, 2026-07-15) and so have no controls, but stay config-editable.
///
/// The `base` parameter is the whole point: without it, every edit in the pane would
/// silently reset a hand-tuned radius to the default. Same shape, and the same reason, as
/// [`fold_settings_form`]. The caller clamps.
fn fold_subtitle_style_form(
    base: &blaze_app_core::subtitle::SubtitleStyle,
    f: &ffi::SubtitleStyleFfi,
) -> blaze_app_core::subtitle::SubtitleStyle {
    use blaze_app_core::subtitle::px_to_ratio;
    blaze_app_core::subtitle::SubtitleStyle {
        // "" (the picker's "System" row) means the system font, exactly as an absent
        // `font_family` key does — `SubtitleStyle::font` enforces the same rule again on
        // the read side, so a stray whitespace name can't reach the shaper either.
        font_family: Some(f.font_family.clone()).filter(|s| !s.trim().is_empty()),
        size_pct: f.size_pct,
        picture_scale: f.picture_scale,
        // The text's own alpha has no control and is preserved: the pane's Opacity is the
        // master below.
        color: [f.color_r, f.color_g, f.color_b, base.color[3]],
        opacity: f.opacity,
        outline_ratio: px_to_ratio(f.outline_px),
        outline_color: [f.outline_r, f.outline_g, f.outline_b, f.outline_a],
        shadow: f.shadow_on.then_some(blaze_app_core::subtitle::Shadow {
            dx_ratio: px_to_ratio(f.shadow_dx_px),
            dy_ratio: px_to_ratio(f.shadow_dy_px),
            blur_ratio: px_to_ratio(f.shadow_blur_px),
            color: [f.shadow_r, f.shadow_g, f.shadow_b, f.shadow_a],
        }),
        background: [
            f.background_r,
            f.background_g,
            f.background_b,
            f.background_a,
        ],
        // Not in the form — preserved.
        background_radius_ratio: base.background_radius_ratio,
        background_pad_ratio: base.background_pad_ratio,
        vertical_offset_pct: f.vertical_offset_pct,
        max_line_pct: f.max_line_pct,
        line_spacing: f.line_spacing,
    }
}

/// The style of the dates going by, as the settings form has it.
fn passing_date_code(style: blaze_app_core::settings::PassingDate) -> u8 {
    use blaze_app_core::settings::PassingDate;
    match style {
        PassingDate::Off => 0,
        PassingDate::System => 1,
        PassingDate::Iso => 2,
        PassingDate::MonthFirst => 3,
        PassingDate::DayFirst => 4,
    }
}

/// Fold an edited Settings form back onto `base`, preserving the fields the form doesn't
/// expose (the remembered fullscreen state, window geometry), clamped to valid ranges —
/// the egui `SettingsDraft::to_settings` mirrored. Pure (no I/O), so it's unit-testable
/// without touching the user's real settings.toml (`SettingsEdited` → `apply_settings`
/// persists).
fn fold_settings_form(
    base: &blaze_app_core::settings::Settings,
    form: &ffi::SettingsFormFfi,
    refresh_hz: u32,
) -> blaze_app_core::settings::Settings {
    use blaze_app_core::settings::{
        AppearanceMode, CopyPhoto, CursorAutoHide, DescribeBackend, Downloads, EscFullscreen,
        InfoLineAlign, PassingDate, ScaleModePref, ScrollAction, SoundPicture, StartupMode,
    };
    let mut s = base.clone();
    s.start_speed = form.start_speed;
    s.ramp_secs = form.ramp_secs;
    // The slider tops out at the refresh rate; that ceiling means "uncapped" (0).
    s.max_advance_rate = if form.max_fps >= refresh_hz.max(1) {
        0
    } else {
        form.max_fps
    };
    s.hold_delay_ms = form.hold_delay_ms;
    s.scroll_action = match form.scroll_action {
        1 => ScrollAction::Zoom,
        _ => ScrollAction::Pan,
    };
    s.recursive = form.recursive;
    s.scale_mode = match form.scale_mode {
        1 => ScaleModePref::Fill,
        2 => ScaleModePref::Original,
        _ => ScaleModePref::Fit,
    };
    s.appearance_mode = match form.appearance_mode {
        1 => AppearanceMode::Light,
        2 => AppearanceMode::Dark,
        _ => AppearanceMode::System,
    };
    s.info_line_align = match form.info_line_align {
        0 => InfoLineAlign::Left,
        1 => InfoLineAlign::Center,
        _ => InfoLineAlign::Right,
    };
    s.show_image_info = form.show_image_info;
    s.glass_toolbar = form.glass_toolbar;
    s.info_show_folder = form.info_show_folder;
    s.info_show_filename = form.info_show_filename;
    s.info_show_resolution = form.info_show_resolution;
    s.info_show_codec = form.info_show_codec;
    s.letterbox = [form.letterbox_r, form.letterbox_g, form.letterbox_b];
    s.letterbox_light = [
        form.letterbox_light_r,
        form.letterbox_light_g,
        form.letterbox_light_b,
    ];
    s.panel_opacity = form.panel_opacity;
    s.model_color = [form.model_color_r, form.model_color_g, form.model_color_b];
    s.model_cut_color = [
        form.model_cut_color_r,
        form.model_cut_color_g,
        form.model_cut_color_b,
    ];
    s.model_spin_rpm = blaze_app_core::settings::clamp_spin_rpm(form.model_spin_rpm);
    s.startup_mode = match form.startup_mode {
        0 => StartupMode::Fullscreen,
        1 => StartupMode::Windowed,
        _ => StartupMode::Remember,
    };
    s.esc_fullscreen = match form.esc_fullscreen {
        0 => EscFullscreen::Quit,
        2 => EscFullscreen::Leave,
        _ => EscFullscreen::Ask,
    };
    s.copy_photo = match form.copy_photo {
        1 => CopyPhoto::Picture,
        2 => CopyPhoto::WithFile,
        _ => CopyPhoto::Ask,
    };
    s.library_downloads = match form.library_downloads {
        0 => Downloads::Conserve,
        2 => Downloads::Full,
        _ => Downloads::Automatic,
    };
    s.passing_date = match form.passing_date {
        0 => PassingDate::Off,
        2 => PassingDate::Iso,
        3 => PassingDate::MonthFirst,
        4 => PassingDate::DayFirst,
        _ => PassingDate::System,
    };
    s.slideshow_interval_secs = form.slideshow_interval_secs;
    s.deinterlace = form.deinterlace;
    s.movie_night_mode = form.movie_night_mode;
    s.sound_picture = match form.sound_picture {
        1 => SoundPicture::Spectrogram,
        2 => SoundPicture::ColoredWaveform,
        3 => SoundPicture::None,
        _ => SoundPicture::Waveform,
    };
    s.continuous_episodes = form.continuous_episodes;
    s.slideshow_motion = form.slideshow_motion;
    s.cursor_auto_hide = match form.cursor_auto_hide {
        0 => CursorAutoHide::Always,
        2 => CursorAutoHide::Never,
        _ => CursorAutoHide::Playback,
    };
    // Pin a folder only when the toggle is on *and* one was chosen (egui parity).
    s.picker_dir = if form.picker_fixed && !form.picker_dir.is_empty() {
        Some(PathBuf::from(form.picker_dir.clone()))
    } else {
        None
    };
    s.mute_live_audio = form.mute_live_audio;
    s.describe_backend = match form.describe_backend {
        1 => DescribeBackend::AppleOnDevice,
        2 => DescribeBackend::LocalEndpoint,
        _ => DescribeBackend::Auto,
    };
    s.describe_endpoint = form.describe_endpoint.trim().to_string();
    s.describe_model = form.describe_model.trim().to_string();
    let prompt = form.describe_prompt.trim();
    s.describe_prompt = (!prompt.is_empty()).then(|| prompt.to_string());
    s.describe_max_tokens = form.describe_max_tokens;
    s.describe_auto = form.describe_auto;
    s.speak_descriptions = form.speak_descriptions;
    s.clamp();
    s
}

/// The launch-preflight CLI parse (task #78): the Swift host calls this FIRST — before
/// any window, before Sparkle, before the engine is built — with the **full**
/// `ProcessInfo.processInfo.arguments` (argv[0] included; clap consumes the first element
/// as the program name) and the bundle's version string. A free function on purpose: a
/// terminal `--help` must never construct the decode pool just to print text.
///
/// The outcome mirrors the winit shell's `report_cli_error_and_exit` split:
/// - `proceed = true` → run the app normally (`text` is empty). The host later feeds the
///   same argv through [`AppCoreHandle::apply_launch_args`] to apply the overrides.
/// - `proceed = false` → render `text` (help / version / a usage error) to the stream
///   `use_stderr` picks and exit with `exit_code` (clap's own: 0 help/version, 2 usage).
///
/// Mixed strictness (the winit contract): a nonexistent positional path is a usage error
/// here — same message text, exit 2 — so a typo'd path never launches an empty viewer.
///
/// `stdout_tty` / `stderr_tty`: whether each stream is a terminal (Swift's `isatty`).
/// The winit shell gets colored help for free (`clap::Error::print` styles at print
/// time), but here the text crosses the FFI as a plain string — so the render picks
/// ANSI or plain per the stream the host will actually write to. A pipe / redirect
/// stays clean; a terminal gets the same bold-yellow/cyan/green help Windows shows.
fn cli_preflight(
    argv: Vec<String>,
    version: String,
    stdout_tty: bool,
    stderr_tty: bool,
) -> ffi::LaunchPreflightFfi {
    match blaze_cli::parse_from(argv, &version) {
        Ok(cli) => {
            if let Some(p) = blaze_app_core::opening::first_missing(&cli.launch_paths()) {
                return ffi::LaunchPreflightFfi {
                    proceed: false,
                    text: format!(
                        "{}: no such file or folder: {}",
                        blaze_app_core::APP_NAME,
                        p.display()
                    ),
                    use_stderr: true,
                    exit_code: 2,
                };
            }
            ffi::LaunchPreflightFfi {
                proceed: true,
                text: String::new(),
                use_stderr: false,
                exit_code: 0,
            }
        }
        Err(e) => {
            let rendered = e.render();
            let tty = if e.use_stderr() {
                stderr_tty
            } else {
                stdout_tty
            };
            ffi::LaunchPreflightFfi {
                proceed: false,
                text: if tty {
                    rendered.ansi().to_string()
                } else {
                    rendered.to_string()
                },
                use_stderr: e.use_stderr(),
                exit_code: e.exit_code(),
            }
        }
    }
}

/// Preview the built-in wording without accepting it as a custom template.
fn describe_instruction(max_tokens: u32) -> String {
    blaze_app_core::prompt::default_instruction(max_tokens).to_owned()
}

/// The AI settings tab's **Test connection** probe (task #44): the core's shared summary
/// (`describe::probe_report` — reachability, model count, the vision-model check, and the
/// URL actually used when a missing `/v1` was added). Stateless + blocking — Swift calls
/// it off the main thread.
fn probe_describe_endpoint(url: String) -> ffi::ProbeResultFfi {
    let r = blaze_app_core::describe::probe_report(&url);
    ffi::ProbeResultFfi {
        ok: r.ok,
        message: r.message,
        // Vision-first, newline-joined for the host to split into the Model picker.
        models: r.models.join("\n"),
    }
}

/// Map a core [`contract::CoreEffect`] to the FFI enum the Swift host switches on.
fn map_effect(e: contract::CoreEffect) -> ffi::CoreEffectFfi {
    use contract::CoreEffect as C;
    use ffi::CoreEffectFfi as E;
    match e {
        C::RequestRender => E::RequestRender,
        C::SetTitle(title) => E::SetTitle(title),
        C::Quit => E::Quit,
        C::SetWake(None) => E::ClearWake,
        // The wake deadline crosses as seconds-from-now (an `Instant` has no meaning across
        // the FFI): 0.0 = wake immediately. Converted at drain time — the host schedules its
        // timer in the same event turn, so the relative delay stays accurate.
        C::SetWake(Some(at)) => {
            E::SetWake(at.saturating_duration_since(Instant::now()).as_secs_f64())
        }
        // A genuinely host-side command — now just Quit's window teardown (Recursive /
        // ShowArchives / CancelScan / DeletePermanent were all inverted into the core, #131).
        // Carried by its stable snake_case action id. Esc quits through THIS (the keymap resolves
        // Escape → Action::Quit → a host-side flow action), not through `CoreEffect::Quit` — the
        // host matches "quit".
        C::ShellFlowAction(action) => E::ShellFlowAction(action.id().to_string()),
        // A user-facing error (bad open, refused archive, …) — an NSAlert once the NS2
        // dialogs land; the host logs it until then.
        C::ReportError(msg) => E::ReportError(msg),
        // The native open panels (the empty-deck buttons + the O / ⇧O keys + the future
        // File menu): the host runs an NSOpenPanel at `start_dir` and feeds the picked
        // paths back through `open_paths` — the same classify-and-open as a drop.
        C::OpenFilePanel { start_dir } => {
            E::OpenFilePanel(start_dir.to_string_lossy().into_owned())
        }
        C::OpenFolderPanel { start_dir } => {
            E::OpenFolderPanel(start_dir.to_string_lossy().into_owned())
        }
        C::ShowSavePanel {
            request_id,
            start_dir,
            suggested_name,
            extension,
        } => E::ShowSavePanel(
            request_id,
            start_dir.to_string_lossy().into_owned(),
            suggested_name,
            extension.to_string(),
        ),
        // Pointer cursor, by kind name — the host maps to NSCursor (hover feedback for the
        // on-canvas controls, the pan hand, the hidden viewer cursor).
        C::SetCursor(kind) => {
            use contract::CursorKind as K;
            E::SetCursor(
                match kind {
                    K::Default => "default",
                    K::Hidden => "hidden",
                    K::Grab => "grab",
                    K::Grabbing => "grabbing",
                    K::Pointer => "pointer",
                    // Never produced on the Mac (it selects PDF text with PDFKit in the host);
                    // Swift's default arm shows the arrow for it.
                    K::Text => "text",
                }
                .to_string(),
            )
        }
        // Reveal in Finder (File ▸ Show in Finder / the context menu) — NSWorkspace.
        C::ShowInPhotos(photo) => E::ShowInPhotos(photo),
        C::RevealPath(path) => E::RevealPath(path.to_string_lossy().into_owned()),
        C::AskOpenElsewhere(path) => E::AskOpenElsewhere(path.to_string_lossy().into_owned()),
        C::OpenElsewhere(path) => E::OpenElsewhere(path.to_string_lossy().into_owned()),
        C::ConnectToServer => E::ConnectToServer,
        // The Live Photo's audio track (its companion .mov) — the host owns AVAudioPlayer.
        C::StartLiveAudio { path, at_secs } => {
            E::StartLiveAudio(path.to_string_lossy().into_owned(), at_secs)
        }
        C::StopLiveAudio => E::StopLiveAudio,
        // Speak descriptions (task #159): the host speaks with the system voice, or hands the
        // text to VoiceOver as an announcement while VoiceOver is running.
        C::Speak(text) => E::Speak(text),
        C::StopSpeech => E::StopSpeech,
        C::PauseLiveAudio => E::PauseLiveAudio,
        C::ResumeLiveAudio => E::ResumeLiveAudio,
        // macOS native video (task 79.9): the shell owns AVPlayer + AVPlayerLayer.
        C::PlayVideo {
            path,
            session_id,
            muted,
            start_secs,
        } => E::PlayVideo(
            path.to_string_lossy().into_owned(),
            session_id.0,
            muted,
            start_secs,
        ),
        C::PlayVideoBytes {
            name,
            session_id,
            muted,
            start_secs,
        } => E::PlayVideoBytes(name, session_id.0, muted, start_secs),
        C::SlideProgress(p) => match p {
            Some(p) => E::SlideProgress(p.part, p.left.unwrap_or(0.0)),
            None => E::SlideProgress(-1.0, 0.0),
        },
        C::PrepareLibraryVideo(film) => {
            let film = film.unwrap_or_default();
            E::PrepareLibraryVideo(film.id, film.motion, film.may_download)
        }
        C::PlayLibraryVideo {
            may_download,
            id,
            motion,
            session_id,
            muted,
            start_secs,
        } => E::PlayLibraryVideo(id, motion, may_download, session_id.0, muted, start_secs),
        C::RequestVideoPoster {
            request_id,
            item,
            name,
            max_edge,
        } => E::RequestVideoPoster(request_id, item as u64, name, max_edge),
        C::GrabVideoFrame {
            request_id,
            session_id,
            at_secs,
            max_edge,
        } => E::GrabVideoFrame(request_id, session_id.0, at_secs, max_edge),
        C::StopVideo { session_id } => E::StopVideo(session_id.0),
        C::PauseVideo { session_id } => E::PauseVideo(session_id.0),
        C::ResumeVideo { session_id } => E::ResumeVideo(session_id.0),
        C::SeekVideoBy {
            session_id,
            generation,
            delta_ms,
        } => E::SeekVideoBy(session_id.0, generation.0, delta_ms),
        C::SeekVideoTo {
            session_id,
            generation,
            position,
        } => E::SeekVideoTo(session_id.0, generation.0, position.as_secs_f64()),
        C::StepVideo {
            session_id,
            forward,
        } => E::StepVideo(session_id.0, forward),
        C::SetVideoMuted { session_id, muted } => E::SetVideoMuted(session_id.0, muted),
        // The borderless fullscreen speed mode (F) ↔ windowed. `true` = fullscreen.
        C::SetWindowMode(mode) => {
            E::SetWindowMode(matches!(mode, contract::WindowMode::Fullscreen))
        }
        C::LeaveNativeFullscreen => E::LeaveNativeFullscreen,
        // Esc-teardown step 1: hide before quitting so nothing flashes.
        C::HideWindow => E::HideWindow,
        C::TrashSound { undone } => E::TrashSound(undone),
        // A chrome dialog, by kind name. "about" maps to the standard NSApplication
        // about panel (ADR-021's resolved choice); the rest arrive with the NS2 dialogs.
        C::ShowDialog(kind) => {
            use contract::DialogKind as D;
            E::ShowDialog(
                match kind {
                    D::About => "about",
                    D::Settings => "settings",
                    D::Confirm => "confirm",
                    D::Message => "message",
                    D::Password => "password",
                    D::AskImage => "ask_image",
                    D::GoToPage => "go_to_page",
                    D::GoToDate => "go_to_date",
                    D::Loading => "loading",
                    D::Scanning => "scanning",
                    D::ExportSize => "export_size",
                    D::QuitPrompt => "quit",
                    D::ChooseAlbum => "choose_album",
                    D::NameAlbum => "name_album",
                    D::LoseSelection => "lose_selection",
                    D::RenameMany => "rename_many",
                    D::NameFile => "name_file",
                    D::RenameQuestion => "rename_question",
                    D::RenameInterrupted => "rename_interrupted",
                    D::CopyPrompt => "copy",
                }
                .to_string(),
            )
        }
        // The right-click photo context menu (task #41): the host builds the popup from
        // these flags, including separate reveal and file modification permissions.
        C::ShowContextMenu(s) => E::ShowContextMenu(
            s.has_image,
            s.has_motion,
            s.can_reveal,
            s.can_modify_file,
            s.fullscreen,
            s.compare_pinned,
            s.compare_pinned_here,
            s.can_export,
        ),
        // The password sheet's "Checking…" state while a submitted entry re-opens the
        // archive. (CloseDialog is handled in `next_effect` — it updates the shown-dialog
        // mirror there.)
        C::SetDialogChecking => E::SetDialogChecking,
        // Session-video audio (task #84 §7): the host owns the AVAudioEngine sink; the
        // Rust FFmpeg decoder behind it is driven through the video_audio_* accessors.
        // (StartVideoAudio is intercepted in `next_effect` — the input must be stashed.)
        C::StopVideoAudio => {
            forget_audio_input();
            E::StopVideoAudio
        }
        C::SelectAudioTrack { row } => E::SelectAudioTrack(row),
        C::PauseVideoAudio => E::PauseVideoAudio,
        C::ResumeVideoAudio => E::ResumeVideoAudio,
        C::SeekVideoAudio { position } => E::SeekVideoAudio(position.as_secs_f64()),
        C::SetVideoAudioMuted(muted) => E::SetVideoAudioMuted(muted),
        C::SetPlaybackSpeed(speed) => E::SetPlaybackSpeed(speed),
        _ => E::Other,
    }
}

// ── Session-video audio: the owned off-main decoder seam (task #84 §7, plan §7/1E) ──
//
// The FFmpeg audio decoder used to live in an `Option<FfAudioDecoder>` field on the
// `@MainActor`-bound `AppCoreHandle`, so every open/read/seek/refill contended with
// the UI + pump (R5). It now lives behind a raw `usize` pointer the host wraps in a
// Swift `OwnedAudioDecoder` and drives on a dedicated serial feeder queue — off the
// main actor. swift-bridge 0.1.59 cannot return an owned opaque type, hence the
// pointer (mirrors `attach_layer`'s `layer_ptr: usize`). A `VideoInput` also cannot
// cross the bridge, so `StartVideoAudio` stashes it in the thread-safe global below
// and the host pulls it via `open_stashed_session_audio` from the feeder queue.

/// Consecutive transient (watchdog/cancel) read/seek stalls tolerated before the
/// decoder is declared failed (plan 1G). At the 10 s op-deadline that's up to ~60 s
/// of a network share being unreachable before audio gives up honestly — long
/// enough to ride out a real hiccup, bounded so a dead share can't retry forever.
#[cfg(feature = "ffvideo")]
const MAX_TRANSIENT_STRIKES: u32 = 6;

/// The boxed, exclusively-owned session-audio decoder handed to Swift as a raw
/// `usize`. `failed` records a mid-stream decode/seek error so [`session_audio_state`]
/// reports it **distinctly from a clean EOF** (R12): a corrupt tail is no longer
/// indistinguishable from the end of the stream. `transient_strikes` counts
/// consecutive recoverable stalls (a slow network read) so playback rebuffers and
/// retries rather than dying, up to [`MAX_TRANSIENT_STRIKES`] (plan 1G).
#[cfg(feature = "ffvideo")]
struct SessionAudioDecoder {
    inner: blaze_app_core::SoundDecoder,
    /// Its sound at the playback speed (task #201).
    paced: blaze_app_core::Paced,
    /// The container this was opened from, kept so a **track switch** (#99) can re-open
    /// without going back to `AUDIO_STASH` — that slot is consumed on success and the next
    /// video overwrites it, so it is not a session-lifetime store. Cheap either way: a
    /// `PathBuf`, or an `Arc` clone of bytes the video producer is already holding.
    input: AudioFrom,
    failed: bool,
    transient_strikes: u32,
}

/// One-slot stash for the `StartVideoAudio` container input, keyed by session id.
/// Written on the main actor (in `next_effect`), read on the host's feeder queue
/// (in `open_stashed_session_audio`) — the `Mutex` bridges the two. `VideoInput`
/// is `Send` (a path, or an `Arc<Vec<u8>>` for archive bytes).
/// What the sound comes from: a film, or a song (task #179), which only opens on the restricted
/// input.
#[cfg(feature = "ffvideo")]
#[derive(Clone)]
enum AudioFrom {
    Film(blaze_app_core::video::VideoInput),
    Song(blaze_app_core::AudioInput),
}

#[cfg(feature = "ffvideo")]
struct AudioOpen {
    session_id: u64,
    input: AudioFrom,
    selected: Option<usize>,
    night_mode: bool,
}
#[cfg(feature = "ffvideo")]
static AUDIO_STASH: std::sync::Mutex<Option<AudioOpen>> = std::sync::Mutex::new(None);

/// Stash the container input for `session_id`, replacing any prior slot (a new
/// session supersedes an old, never-opened one).
#[cfg(feature = "ffvideo")]
fn stash_audio_input(session_id: u64, input: AudioFrom, selected: Option<usize>, night_mode: bool) {
    *AUDIO_STASH.lock().unwrap_or_else(|e| e.into_inner()) = Some(AudioOpen {
        session_id,
        input,
        selected,
        night_mode,
    });
}

/// Nobody will open it any more. A song that couldn't be opened waits here for another try, and one from an archive is
/// all of it, unpacked.
fn forget_audio_input() {
    #[cfg(feature = "ffvideo")]
    {
        *AUDIO_STASH.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Open the audio decoder over the container `StartVideoAudio` stashed for
/// `session_id`, **off the main actor**. Returns a nonzero pointer to a boxed
/// [`SessionAudioDecoder`] on success, or `0` for no-audio / open failure. The
/// stash is **consumed on success and kept on failure** so the host can retry the
/// open without the core re-issuing the effect — fixing the old
/// consume-on-failure bug (the audit's "`video_audio_open` consumes the stashed
/// input on failure").
fn open_stashed_session_audio(session_id: u64) -> usize {
    #[cfg(feature = "ffvideo")]
    {
        let (input, selected, night_mode) = {
            let guard = AUDIO_STASH.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                Some(open) if open.session_id == session_id => {
                    (open.input.clone(), open.selected, open.night_mode)
                }
                _ => return 0,
            }
        };
        // Capped at stereo: AVAudioEngine's graph rejects wider standard formats
        // (the MKV-5.1 abort) — 5.1/7.1 folds down in the decoder. `track: None` =
        // the R10 policy picks; `session_audio_set_track` overrides it later (#99).
        use blaze_app_core::SoundDecoder as Decoder;
        let opened = match &input {
            AudioFrom::Film(input) => Decoder::open_movie(input, 2, selected, night_mode),
            AudioFrom::Song(input) => Decoder::open_audio(input, 2).map_err(|e| e.to_string()),
        };
        match opened {
            Ok(inner) => {
                let mut guard = AUDIO_STASH.lock().unwrap_or_else(|e| e.into_inner());
                if guard
                    .as_ref()
                    .is_some_and(|open| open.session_id == session_id)
                {
                    *guard = None; // consumed on success
                }
                let at = std::time::Duration::ZERO;
                Box::into_raw(Box::new(SessionAudioDecoder {
                    paced: blaze_app_core::Paced::new(inner.rate(), inner.channels(), at),
                    inner,
                    input,
                    failed: false,
                    transient_strikes: 0,
                })) as usize
            }
            Err(e) => {
                // The stash survives for a retry. The reason can have a song's name in it.
                let why = blaze_app_core::console::reason(&e);
                eprintln!("video audio open failed: {why}");
                0
            }
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = session_id;
        0
    }
}

/// Which stream the owned decoder is playing (`-1` if `ptr` is null) — the container's real
/// index, comparable to the catalog's `local_id` (task #99).
///
/// The tick in Playback ▸ Audio comes from **this**, never from re-running the selection
/// policy in the core: a guess that disagreed with what you are hearing would be worse than
/// no tick. It is also how a rejected switch stays honest — ask for a stale track, get the
/// policy's pick, and this reports which one that was.
fn session_audio_stream_index(ptr: usize) -> i64 {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return -1;
        }
        // SAFETY: nonzero `ptr` is a live `Box::into_raw(SessionAudioDecoder)`;
        // the host guarantees single-threaded, non-freed access (feeder queue).
        let d = unsafe { &*(ptr as *const SessionAudioDecoder) };
        d.inner.stream_index() as i64
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        -1
    }
}

/// Re-open the owned decoder on audio stream `track` (task #99), **in place**: the pointer
/// stays valid either way, so the host never has to swap or free anything.
///
/// `true` = switched; the caller must then rebuild its format (rate/channels can differ —
/// a 5.1 commentary beside a stereo main is the normal case, not an edge one), re-base its
/// PTS clock, and re-arm feeding.
///
/// `false` = **the old decoder is untouched and still playing**. That is the whole shape of
/// this call: a failed switch must cost you the choice, not the sound. (A `track` that is
/// stale or isn't audio doesn't even reach here as a failure — `open_track` falls back to
/// the policy and returns `true`, with `session_audio_stream_index` reporting what you
/// actually got.)
fn session_audio_set_track(ptr: usize, track: usize) -> bool {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return false;
        }
        // SAFETY: as above — the host serializes every pointer call on its feeder queue,
        // so there is no concurrent read while this replaces the decoder.
        let d = unsafe { &mut *(ptr as *mut SessionAudioDecoder) };
        let AudioFrom::Film(input) = &d.input else {
            return false; // a song's other tracks aren't offered
        };
        match blaze_app_core::SoundDecoder::open_movie(input, 2, Some(track), d.inner.night_mode())
        {
            Ok(inner) => {
                d.inner = inner; // the old decoder drops here
                let at = std::time::Duration::ZERO;
                d.paced.restart(d.inner.rate(), d.inner.channels(), at);
                d.failed = false;
                d.transient_strikes = 0;
                true
            }
            Err(e) => {
                eprintln!("video audio: track switch failed, keeping the current track: {e}");
                false
            }
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = (ptr, track);
        false
    }
}

/// Native sample rate of the owned decoder (`0` if `ptr` is null). `ptr` must come
/// from [`open_stashed_session_audio`] and not yet be freed; the host serializes
/// all pointer calls on its feeder queue.
fn session_audio_rate(ptr: usize) -> u32 {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return 0;
        }
        // SAFETY: nonzero `ptr` is a live `Box::into_raw(SessionAudioDecoder)`;
        // the host guarantees single-threaded, non-freed access (feeder queue).
        let d = unsafe { &*(ptr as *const SessionAudioDecoder) };
        d.inner.rate()
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0
    }
}

/// How long the song of the owned decoder is, in seconds. `0` for a film or when it doesn't say.
/// Same pointer contract as [`session_audio_rate`].
fn session_audio_length(ptr: usize) -> f64 {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return 0.0;
        }
        // SAFETY: see `session_audio_rate`.
        let d = unsafe { &*(ptr as *const SessionAudioDecoder) };
        let length = d.inner.facts().and_then(|f| f.duration);
        length.unwrap_or_default().as_secs_f64()
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0.0
    }
}

/// Emitted channel count of the owned decoder (native, or 2 when a wider source
/// folded down). `0` if `ptr` is null. Same pointer contract as [`session_audio_rate`].
fn session_audio_channels(ptr: usize) -> u32 {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return 0;
        }
        // SAFETY: see `session_audio_rate`.
        let d = unsafe { &*(ptr as *const SessionAudioDecoder) };
        u32::from(d.inner.channels())
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0
    }
}

/// Decode up to `max_frames` interleaved f32 sample frames. Empty = end of stream,
/// a **transient** stall (rebuffering), or a decode failure — the caller reads
/// [`session_audio_state`] to tell them apart. A fatal error latches `failed` (R12);
/// a transient watchdog abort (a slow network read) counts a strike and rebuffers,
/// only latching `failed` after [`MAX_TRANSIENT_STRIKES`] in a row (plan 1G). A
/// successful read clears the strike count. Same pointer contract as
/// [`session_audio_rate`], plus exclusive `&mut` (no concurrent read/seek).
fn session_audio_read(ptr: usize, max_frames: u32) -> Vec<f32> {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return Vec::new();
        }
        // SAFETY: see `session_audio_rate`; the feeder queue serializes read/seek.
        let d = unsafe { &mut *(ptr as *mut SessionAudioDecoder) };
        if d.failed {
            return Vec::new();
        }
        match d.paced.read(max_frames as usize, |n| d.inner.read(n)) {
            Ok(chunk) => {
                d.transient_strikes = 0; // the read landed — the stall (if any) is over
                chunk
            }
            Err(e) if e.is_transient() => {
                // A slow read tripped the watchdog — rebuffer + retry, don't die.
                d.transient_strikes += 1;
                if d.transient_strikes >= MAX_TRANSIENT_STRIKES {
                    eprintln!(
                        "video audio: giving up after {} stalled reads: {e}",
                        d.transient_strikes
                    );
                    d.failed = true;
                }
                Vec::new()
            }
            Err(e) => {
                eprintln!("video audio read failed: {e}");
                d.failed = true;
                Vec::new()
            }
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = (ptr, max_frames);
        Vec::new()
    }
}

/// The decoder's stream state: `0` Ok (more to read), `1` Eof (clean end), `2`
/// Failed (a latched decode/seek error, R12 — distinct from EOF), `3` Rebuffering (a
/// transient stall — empty now, but keep retrying, not EOF; plan 1G), `4` Eof with something
/// left that can't be played. A null pointer
/// reads as Failed, never as a clean EOF. Same pointer contract as
/// [`session_audio_rate`].
fn session_audio_state(ptr: usize) -> u8 {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return 2; // Failed — a missing decoder is an error, not a clean end
        }
        // SAFETY: see `session_audio_rate`.
        let d = unsafe { &*(ptr as *const SessionAudioDecoder) };
        if d.failed {
            2
        } else if d.inner.at_eof() && !d.paced.holds_some() {
            1 + 3 * u8::from(d.inner.ended_early())
        } else if d.transient_strikes > 0 {
            3 // a transient stall is in progress — rebuffer, don't treat as EOF
        } else {
            0
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        2
    }
}

/// Seek the owned decoder; returns the new clock anchor in seconds (the host's
/// scheduling epoch — landing is within one audio frame of the target). A seek
/// error latches `failed` (R12) and returns the requested position. Same pointer
/// contract as [`session_audio_read`].
fn session_audio_seek(ptr: usize, secs: f64) -> f64 {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return secs;
        }
        // SAFETY: see `session_audio_rate`; the feeder queue serializes read/seek.
        let d = unsafe { &mut *(ptr as *mut SessionAudioDecoder) };
        if d.failed {
            return secs;
        }
        match d
            .inner
            .seek(std::time::Duration::from_secs_f64(secs.max(0.0)))
        {
            Ok(anchor) => {
                d.transient_strikes = 0;
                d.paced.restart(d.inner.rate(), d.inner.channels(), anchor);
                anchor.as_secs_f64()
            }
            // A watchdog-aborted seek is transient (slow network) — don't latch
            // failed; the next read/seek retries. Return the requested position so
            // the host's clock epoch is sane meanwhile (plan 1G).
            Err(e) if e.is_transient() => {
                eprintln!("video audio: seek stalled (will retry): {e}");
                secs
            }
            Err(e) => {
                eprintln!("video audio seek failed: {e}");
                d.failed = true;
                secs
            }
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = (ptr, secs);
        secs
    }
}

/// The speeds on offer, slowest first (task #201).
fn server_place(text: &str) -> String {
    blaze_app_core::network_place::json(text)
}

fn is_server_address(text: &str) -> bool {
    blaze_app_core::network_place::is_address(text)
}

fn server_refused(status: i32, text: &str) -> String {
    blaze_app_core::network_place::refused_by_macos(status, text)
}

fn playback_speeds() -> Vec<f32> {
    blaze_app_core::playback_speed::SPEEDS.to_vec()
}

/// What a menu calls a kind of file. Empty after the last one.
fn media_name(media: u8) -> String {
    let media = blaze_app_core::media::Media::ALL.get(usize::from(media));
    media.map_or(String::new(), |m| m.words().into())
}

fn playback_speed_label(speed: f32) -> String {
    blaze_app_core::playback_speed::label(speed)
}

/// Play at `speed` from `heard` on, in seconds: what comes out of the speakers now, not what was read
/// last (task #201). Returns where the next read starts, as a seek does. Same pointer contract as
/// [`session_audio_read`].
fn session_audio_set_speed(ptr: usize, speed: f32, heard: f64) -> f64 {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return heard;
        }
        // SAFETY: see `session_audio_rate`; the feeder queue serializes read/seek.
        let d = unsafe { &mut *(ptr as *mut SessionAudioDecoder) };
        let place = std::time::Duration::from_secs_f64(heard.max(0.0));
        if let Some(at) = d.paced.set_speed(speed, place) {
            return at.as_secs_f64();
        }
        session_audio_seek(ptr, heard)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = (ptr, speed);
        heard
    }
}

/// Go on at `speed` without a seam after `at` of the frames read since the last seek. `instead` takes
/// back the last turn, which came too late. Returns how many
/// of them still have the old speed and the place after them, in seconds, or nothing if that's too
/// long ago.
fn session_audio_turn(ptr: usize, speed: f32, at: i64, instead: bool) -> Vec<f64> {
    #[cfg(feature = "ffvideo")]
    if ptr != 0 {
        // SAFETY: see `session_audio_rate`; the feeder queue serializes read/seek.
        let d = unsafe { &mut *(ptr as *mut SessionAudioDecoder) };
        if instead && !d.paced.turn_back() {
            return Vec::new();
        }
        let turn = d.paced.turn(speed, at.max(0) as u64);
        return turn.map_or(Vec::new(), |t| vec![t.after as f64, t.place.as_secs_f64()]);
    }
    let _ = (ptr, speed, at, instead);
    Vec::new()
}

/// Free the owned decoder. Must be called **exactly once** per non-null pointer
/// from [`open_stashed_session_audio`] (the Swift `OwnedAudioDecoder` guards this
/// in `deinit`); a null pointer is a no-op. After this the pointer is dangling —
/// no accessor may touch it.
fn session_audio_free(ptr: usize) {
    #[cfg(feature = "ffvideo")]
    {
        if ptr != 0 {
            // SAFETY: nonzero `ptr` is a live box from `open_stashed_session_audio`,
            // freed exactly once by the host's `deinit`-once contract.
            drop(unsafe { Box::from_raw(ptr as *mut SessionAudioDecoder) });
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
    }
}

// ── Sample-buffer video demux: the owned off-main packet source (video-overhaul Phase 3) ──
//
// The AVSampleBufferDisplayLayer presenter wants compressed access units, not decoded
// pixels. FFmpeg (Rust) demuxes the container; the host owns the demuxer behind a raw
// `usize` pointer — opened off the main actor via `open_stashed_demux(session_id)` (input
// stashed by the `PlaySampleBuffer` effect) on a serial reader queue, driven through the
// `demux_*(ptr, …)` free functions, and freed exactly once. Same rationale as the
// session-audio seam above: swift-bridge can't return an owned opaque type, and a
// `VideoInput` can't cross the bridge. `demux_read_packet` advances the demuxer, caches
// the packet's timing/keyframe flags on the handle, and returns the bytes; the host then
// reads the cached metadata via the `demux_packet_*` getters (mirrors the session-audio
// read + separate state-getter split). `demux_state` is 0 Ok / 1 Eof / 2 Failed.

/// The boxed, exclusively-owned demuxer handed to Swift as a raw `usize`. `last`
/// caches the most recently read packet's timing/keyframe flags so the host can read
/// them after `demux_read_packet` returns the bytes; `state` distinguishes a clean EOF
/// (1) from a demux error (2) so the presenter parks vs fails honestly.
#[cfg(feature = "ffvideo")]
struct DemuxHandle {
    demux: blaze_app_core::VideoDemuxer,
    last_pts: i64,
    last_dts: i64,
    last_duration: i64,
    last_is_key: bool,
    state: u8,
}

/// One-slot stash for the `PlaySampleBuffer` container input, keyed by session id.
/// Written on the main actor (`next_effect`), read on the host's reader queue
/// (`open_stashed_demux`) — the `Mutex` bridges the two. `VideoInput` is `Send`.
#[cfg(feature = "ffvideo")]
static DEMUX_STASH: std::sync::Mutex<Option<(u64, blaze_app_core::video::VideoInput)>> =
    std::sync::Mutex::new(None);

/// Stash the container input for `session_id`, replacing any prior slot.
#[cfg(feature = "ffvideo")]
fn stash_demux_input(session_id: u64, input: blaze_app_core::video::VideoInput) {
    *DEMUX_STASH.lock().unwrap_or_else(|e| e.into_inner()) = Some((session_id, input));
}

/// Open the demuxer over the container `PlaySampleBuffer` stashed for `session_id`,
/// **off the main actor**. Returns a nonzero pointer to a boxed [`DemuxHandle`] on
/// success, or `0` on a missing stash / open failure (the presenter then reports a
/// classified failure so the core falls back to the Session route). The stash is
/// consumed on success and kept on failure (retry-safe), mirroring the audio seam.
fn open_stashed_demux(session_id: u64) -> usize {
    #[cfg(feature = "ffvideo")]
    {
        let input = {
            let guard = DEMUX_STASH.lock().unwrap_or_else(|e| e.into_inner());
            match guard.as_ref() {
                Some((id, input)) if *id == session_id => input.clone(),
                _ => return 0,
            }
        };
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        match blaze_app_core::VideoDemuxer::open(&input, cancel) {
            Ok(demux) => {
                let mut guard = DEMUX_STASH.lock().unwrap_or_else(|e| e.into_inner());
                if guard.as_ref().is_some_and(|(id, _)| *id == session_id) {
                    *guard = None; // consumed on success
                }
                Box::into_raw(Box::new(DemuxHandle {
                    demux,
                    last_pts: i64::MIN,
                    last_dts: i64::MIN,
                    last_duration: 0,
                    last_is_key: false,
                    state: 0,
                })) as usize
            }
            Err(e) => {
                eprintln!("sample-buffer demux open failed: {e}"); // stash survives for retry
                0
            }
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = session_id;
        0
    }
}

/// Shared borrow of a live [`DemuxHandle`] from a nonzero pointer. The host serializes
/// every pointer call on its reader queue, so `&`/`&mut` aliasing can't occur.
#[cfg(feature = "ffvideo")]
fn demux_ref<'a>(ptr: usize) -> Option<&'a DemuxHandle> {
    (ptr != 0).then(|| unsafe { &*(ptr as *const DemuxHandle) })
}

/// Video codec: 0 H.264, 1 HEVC, 2 other (routes to the Session fallback).
fn demux_codec(ptr: usize) -> u8 {
    #[cfg(feature = "ffvideo")]
    {
        match demux_ref(ptr).map(|h| h.demux.info().codec) {
            Some(blaze_app_core::VideoCodec::H264) => 0,
            Some(blaze_app_core::VideoCodec::Hevc) => 1,
            _ => 2,
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        2
    }
}

/// Coded (pre-rotation) width / height.
fn demux_width(ptr: usize) -> u32 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(0, |h| h.demux.info().facts.width)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0
    }
}
fn demux_height(ptr: usize) -> u32 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(0, |h| h.demux.info().facts.height)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0
    }
}

/// Stream time base (numerator / denominator) — PTS/DTS units → `CMTime`.
fn demux_time_base_num(ptr: usize) -> i32 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(0, |h| h.demux.info().facts.time_base.0)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0
    }
}
fn demux_time_base_den(ptr: usize) -> i32 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(0, |h| h.demux.info().facts.time_base.1)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0
    }
}

/// Average frame rate (0 when the container doesn't declare one).
fn demux_fps(ptr: usize) -> f64 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(0.0, |h| h.demux.info().facts.fps)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0.0
    }
}

/// Total duration in seconds (0 when unknown/unbounded).
fn demux_duration_secs(ptr: usize) -> f64 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(0.0, |h| {
            h.demux
                .info()
                .facts
                .duration
                .map_or(0.0, |d| d.as_secs_f64())
        })
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0.0
    }
}

/// The video stream's `start_time` in stream time-base units, or `i64::MIN` when the
/// container declares none.
///
/// ⚠ This is what the presentation timeline is measured FROM, and the reader must take it
/// from here rather than from the first packet it happens to see. Those are the same thing
/// only when feeding begins at the top of the file — and a resume (task #94.2) begins at a
/// keyframe minutes in, which would silently redefine "zero" as the resume point and shift
/// the whole timeline under the clock, the scrubber, and the subtitles.
fn demux_start_time_units(ptr: usize) -> i64 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(i64::MIN, |h| {
            h.demux.info().facts.start_time.unwrap_or(i64::MIN)
        })
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        i64::MIN
    }
}

/// Clockwise display rotation (0/90/180/270) from the display matrix.
fn demux_rotation(ptr: usize) -> i32 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(0, |h| h.demux.info().facts.rotation)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0
    }
}

/// NAL length-prefix size (1/2/4); 0 when the stream is Annex B.
fn demux_nal_length_size(ptr: usize) -> u8 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(0, |h| h.demux.info().nal_length_size)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0
    }
}

/// Whether packets are length-prefixed (MP4/MKV) — the representation the
/// CMSampleBuffer path consumes directly. `false` routes to the Session fallback.
fn demux_length_prefixed(ptr: usize) -> bool {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).is_some_and(|h| h.demux.info().length_prefixed)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        false
    }
}

/// Whether the container carries an audio track (drives the presenter's audio start).
fn demux_has_audio(ptr: usize) -> bool {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).is_some_and(|h| h.demux.info().facts.has_audio)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        false
    }
}

/// Codec-private data (the hvcC/avcC atom) for the `CMVideoFormatDescription`.
fn demux_extradata(ptr: usize) -> Vec<u8> {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or_else(Vec::new, |h| h.demux.info().extradata.clone())
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        Vec::new()
    }
}

/// The Dolby Vision configuration box four-CC (`dvcC`/`dvvC`), or empty if the
/// stream carries no DoVi config. Paired with [`demux_dovi_box`].
fn demux_dovi_atom(ptr: usize) -> Vec<u8> {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr)
            .and_then(|h| h.demux.info().dovi.as_ref())
            .map_or_else(Vec::new, |d| d.atom.to_vec())
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        Vec::new()
    }
}

/// The 24-byte DoVi configuration record the host attaches to the sample
/// description under the `demux_dovi_atom` four-CC. Empty when no DoVi config.
fn demux_dovi_box(ptr: usize) -> Vec<u8> {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr)
            .and_then(|h| h.demux.info().dovi.as_ref())
            .map_or_else(Vec::new, |d| d.box_payload.to_vec())
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        Vec::new()
    }
}

/// Dolby Vision profile (0 = none), for diagnostics/routing.
fn demux_dovi_profile(ptr: usize) -> u8 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr)
            .and_then(|h| h.demux.info().dovi.as_ref())
            .map_or(0, |d| d.profile)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0
    }
}

/// Advance the demuxer to the next video access unit and return its compressed
/// bytes. An **empty** result means no packet this call — read [`demux_state`] to
/// tell EOF (1) from a demux error (2). On success the packet's PTS/DTS/duration/
/// keyframe flags are cached for the `demux_packet_*` getters. Exclusive `&mut`
/// (the reader queue serializes read/seek).
fn demux_read_packet(ptr: usize) -> Vec<u8> {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return Vec::new();
        }
        // SAFETY: nonzero `ptr` is a live box from `open_stashed_demux`; the reader
        // queue guarantees single-threaded, non-freed access.
        let h = unsafe { &mut *(ptr as *mut DemuxHandle) };
        match h.demux.read_packet() {
            Ok(Some(pkt)) => {
                h.last_pts = pkt.pts.unwrap_or(i64::MIN);
                h.last_dts = pkt.dts.unwrap_or(i64::MIN);
                h.last_duration = pkt.duration;
                h.last_is_key = pkt.is_key;
                h.state = 0;
                pkt.data
            }
            Ok(None) => {
                h.state = 1; // clean EOF — the presenter parks the last frame
                Vec::new()
            }
            Err(e) => {
                eprintln!("sample-buffer demux read failed: {e}");
                h.state = 2;
                Vec::new()
            }
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        Vec::new()
    }
}

/// PTS of the last [`demux_read_packet`] in time-base units; `i64::MIN` if none.
fn demux_packet_pts(ptr: usize) -> i64 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(i64::MIN, |h| h.last_pts)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        i64::MIN
    }
}
/// DTS of the last read packet in time-base units; `i64::MIN` if none.
fn demux_packet_dts(ptr: usize) -> i64 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(i64::MIN, |h| h.last_dts)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        i64::MIN
    }
}
/// Duration of the last read packet in time-base units (0 if unknown).
fn demux_packet_duration(ptr: usize) -> i64 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(0, |h| h.last_duration)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        0
    }
}
/// Whether the last read packet is a sync sample (keyframe).
fn demux_packet_is_key(ptr: usize) -> bool {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).is_some_and(|h| h.last_is_key)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        false
    }
}

/// Demux state after the last read: 0 Ok, 1 Eof, 2 Failed.
fn demux_state(ptr: usize) -> u8 {
    #[cfg(feature = "ffvideo")]
    {
        demux_ref(ptr).map_or(2, |h| h.state)
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
        2
    }
}

/// Seek the demuxer to a keyframe at or before `secs`, clearing EOF. The host
/// flushes its renderer and re-enqueues from the next keyframe. Exclusive `&mut`.
fn demux_seek(ptr: usize, secs: f64) {
    #[cfg(feature = "ffvideo")]
    {
        if ptr == 0 {
            return;
        }
        // SAFETY: see `demux_read_packet`; the reader queue serializes read/seek.
        let h = unsafe { &mut *(ptr as *mut DemuxHandle) };
        let target = std::time::Duration::from_secs_f64(secs.max(0.0));
        match h.demux.seek(target) {
            Ok(()) => h.state = 0,
            Err(e) => {
                eprintln!("sample-buffer demux seek failed: {e}");
                h.state = 2;
            }
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = (ptr, secs);
    }
}

/// Free the owned demuxer. Must be called **exactly once** per non-null pointer
/// from [`open_stashed_demux`] (the Swift wrapper guards this in `deinit`); a null
/// pointer is a no-op. After this the pointer is dangling.
fn demux_free(ptr: usize) {
    #[cfg(feature = "ffvideo")]
    {
        if ptr != 0 {
            // SAFETY: nonzero `ptr` is a live box from `open_stashed_demux`, freed
            // exactly once by the host's deinit-once contract.
            drop(unsafe { Box::from_raw(ptr as *mut DemuxHandle) });
        }
    }
    #[cfg(not(feature = "ffvideo"))]
    {
        let _ = ptr;
    }
}

fn documentation_links() -> ffi::DocumentationLinks {
    use blaze_app_core::documentation as docs;
    ffi::DocumentationLinks {
        index: docs::INDEX.into(),
        pdf: docs::PDF.into(),
        video: docs::VIDEO.into(),
        blu_ray: docs::BLU_RAY.into(),
        export_metadata: docs::EXPORT_METADATA.into(),
        file_picker: docs::FILE_PICKER.into(),
        text: docs::TEXT.into(),
        subtitles: docs::SUBTITLES.into(),
    }
}

// NOTE: inside `#[swift_bridge::bridge]`, use `//` comments only — a `///` doc comment
// becomes a `#[doc]` attribute that swift-bridge-ir's parser rejects (panics in codegen).
/// Seconds since 1970.
fn unix_now() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |t| t.as_secs() as i64)
}

#[swift_bridge::bridge]
mod ffi {
    #[swift_bridge(swift_repr = "struct")]
    struct DocumentationLinks {
        index: String,
        pdf: String,
        video: String,
        blu_ray: String,
        export_metadata: String,
        file_picker: String,
        text: String,
        subtitles: String,
    }

    // The subset of `CoreEffect` bridged so far (NS1 slice 1). It grows as each effect is
    // wired to a native handler; anything not yet mapped arrives as `Other`.
    enum CoreEffectFfi {
        RequestRender,
        SetTitle(String),
        // Tick again in this many seconds (0.0 = now): held-key pacing, slideshow dwell,
        // the animation's next frame. ClearWake = go idle until the next real event.
        SetWake(f64),
        ClearWake,
        Quit,
        // A host-side command, by stable Action id ("quit" or "documentation").
        ShellFlowAction(String),
        // A user-facing error message — the host presents it natively (NSAlert).
        ReportError(String),
        // Run the native NSOpenPanel at this start directory; picked paths return
        // via open_paths (files+archives / folders respectively).
        OpenFilePanel(String),
        OpenFolderPanel(String),
        // Image export (task #89): run NSSavePanel (request_id, start_dir, suggested_name,
        // extension — "png" / "jpg", the one type allowed); answer via
        // save_panel_resolved(request_id, path) — "" = cancelled.
        ShowSavePanel(u64, String, String, String),
        // Pointer cursor by kind: "default" | "hidden" | "grab" | "grabbing" | "pointer".
        SetCursor(String),
        // A clipboard write is pending — pull it via take_clipboard_text() /
        // clipboard_image_*() + take_clipboard_image(), write to NSPasteboard, toast().
        WriteClipboard,
        // Give the clipboard's files to browse_paste, with this for its `moving`.
        PasteFiles(bool),
        // Reveal this path in Finder (select it in a new window).
        ShowInPhotos(String),
        RevealPath(String),
        // Somebody has opened a file in Browse that Blaze can't show: ask them with elsewhere_question.
        AskOpenElsewhere(String),
        // They've said yes: open it with the program that was named.
        OpenElsewhere(String),
        /// The sheet for a folder on another computer (task #432).
        ConnectToServer,
        // Live Photo audio (path to the companion .mov, start offset in seconds).
        StartLiveAudio(String, f64),
        StopLiveAudio,
        // Speak descriptions (task #159): speak this text (replacing any in progress) / stop.
        Speak(String),
        StopSpeech,
        PauseLiveAudio,
        ResumeLiveAudio,
        // macOS native video (task 79.9): the whole media pipeline is the host's
        // AVPlayer + AVPlayerLayer. PlayVideo(path, session_id, muted, start_secs) opens
        // the clip and presents it over the Metal canvas (revealed on the first frame;
        // the poster shows until then). start_secs>0 = seek there before revealing (the
        // session-only resume position, task #94.2). StopVideo(session_id) tears the
        // player down (navigate / delete / failure); stale callbacks rejected by id.
        PlayVideo(String, u64, bool, f64),
        // Play an archive (ZIP/7z) entry from in-RAM bytes (name, session_id, muted,
        // start_secs): no file URL, so the host pulls the container bytes via
        // take_pending_video_bytes() and serves them to AVPlayer through a custom
        // resource loader (never to disk). start_secs as in PlayVideo.
        PlayVideoBytes(String, u64, bool, f64),
        // A photo library's video, or a Live Photo's film (id, motion, session_id, muted,
        // start_secs): the host asks Photos for it (task #88).
        PlayLibraryVideo(String, bool, bool, u64, bool, f64),
        PrepareLibraryVideo(String, bool, bool),
        /// How full, and the seconds until it's full: 0 = it stands still. Below 0, none.
        SlideProgress(f32, f32),
        // Sample-buffer video (video-overhaul Phase 3): open the clip in the
        // AVSampleBufferDisplayLayer presenter (session_id, muted, start_secs). FFmpeg
        // (Rust) demuxes; the host opens the demuxer via open_stashed_demux(session_id)
        // off the main actor, wraps compressed packets into CMSampleBuffers, and hands
        // decode to VideoToolbox — the DoVi/HDR end-state for MKV/WebM that AVPlayer
        // can't demux. Reveal/stop/pause/seek reuse the native_video_* callback contract.
        PlaySampleBuffer(u64, bool, f64),
        // Generate a poster for a macOS archive video (request_id, item, name, max_edge): the
        // host pulls the entry's bytes via take_pending_poster_bytes(request_id), grabs a
        // frame with AVAssetImageGenerator, and returns it via video_poster_ready().
        RequestVideoPoster(u64, u64, String, u32),
        // Take a frame out of the player (request_id, session_id, at_secs, max_edge) and return it via
        // library_frame_ready().
        GrabVideoFrame(u64, u64, f64, u32),
        StopVideo(u64),
        // Pause / resume the native player (session_id). ResumeVideo also serves replay:
        // when the player is parked at EOS the host seeks to 0 before playing.
        PauseVideo(u64),
        ResumeVideo(u64),
        // A / Shift+A picked audio picker row N (task #99). The host routes it to whichever
        // presenter owns the file and reports the outcome back via audio_track_switched --
        // the same path the Playback > Audio menu uses, so a key and a click cannot drift.
        SelectAudioTrack(usize),
        // Seek the native player by a signed millisecond delta (session_id, generation,
        // delta_ms) — the ±2 s / Shift ±10 s arrow-seek. The host resolves it against
        // AVPlayer's clock, clamps to the seekable range, and reports back via
        // native_video_seek_completed(session_id, generation, finished).
        SeekVideoBy(u64, u64, i64),
        SeekVideoTo(u64, u64, f64),
        // Frame-step one frame forward/back (session_id, forward). The host pauses first
        // and no-ops when the item can't step that direction.
        StepVideo(u64, bool),
        // Mute/unmute the native player in place (session_id, muted).
        SetVideoMuted(u64, bool),
        // Session-video audio (task #84 §7): open the FFmpeg audio decoder for the
        // playing VideoSession (session_id, muted) — the host calls video_audio_open()
        // (the input is stashed Rust-side), builds its AVAudioEngine sink over the
        // video_audio_read/seek accessors, and reports the played-position clock back
        // ~4x/s via video_audio_clock(). Opens PAUSED; ResumeVideoAudio starts it with
        // the video preroll.
        StartVideoAudio(u64, bool),
        // (session, muted, where to start in seconds)
        StartAudio(u64, bool, f64),
        StopVideoAudio,
        PauseVideoAudio,
        ResumeVideoAudio,
        SeekVideoAudio(f64),
        SetVideoAudioMuted(bool),
        // Whatever plays, from here on (task #201).
        SetPlaybackSpeed(f32),
        // true = enter the borderless fullscreen speed mode; false = restore windowed.
        SetWindowMode(bool),
        // Leave the window's own (Spaces) full screen.
        LeaveNativeFullscreen,
        // Hide the window (the Esc-teardown step before Quit).
        HideWindow,
        // Something has gone to the Trash, or has come back (true).
        TrashSound(bool),
        // The menu check/enabled state changed — pull the new one via menu_state().
        MenuStateChanged,
        // A natively-presented rich panel (Help) changed visibility/content — call
        // help_refresh() then read help_visible() + help_row_* and update the view.
        PanelsChanged,
        // Pop the photo context menu at the cursor: (has_image, has_motion, can_reveal,
        // can_modify_file, fullscreen, compare_pinned, compare_pinned_here, can_export) — the curated item
        // set mirrors menu.rs build_context_menu.
        ShowContextMenu(bool, bool, bool, bool, bool, bool, bool, bool),
        // Present a chrome dialog by kind ("about" | "settings" | "confirm" | "message" |
        // "password" | "loading" | "scanning"). "about" = the standard NSApp panel;
        // "settings" opens the Settings window; the rest carry their text via
        // dialog_message() (+ dialog_password_error() for "password") — pull right after
        // the marker, then present. Re-delivery of the SAME kind updates the sheet in
        // place (a scanning re-point, a wrong-password retry).
        ShowDialog(String),
        // Dismiss the shown dialog/sheet (the user's answer was processed, the scan/open
        // finished or failed, …). Also clears the "checking" state.
        CloseDialog,
        // The password sheet's "Checking…" state: a submitted entry is being verified
        // against the archive (disable the field + Unlock until the next ShowDialog/
        // CloseDialog resolves it).
        SetDialogChecking,
        Other,
    }

    // The saved windowed geometry (settings.window): physical px, top-left
    // virtual-desktop origin (winit's convention — shared with the egui build's writes).
    #[swift_bridge(swift_repr = "struct")]
    struct WindowGeometryFfi {
        present: bool,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    }

    // Browse (task #260, `browse.rs`), but for the rows themselves.
    #[swift_bridge(swift_repr = "struct")]
    struct BrowseViewFfi {
        // Open, and not hidden with Tab.
        visible: bool,
        // Another number with every change of the tree beside the rows, 0 without one, and the folder above it.
        tree: u64,
        above: String,
        // Another number whenever the rows are others, and whenever a tile, a size or a date has come.
        version: u64,
        tiles: u64,
        filter: String,
        // A bit for each type that's listed, in the core's order. 0: all of them.
        types: u32,
        // 0 as in the folder, 1 by name, 2 by size, 3 by date, 4 by kind.
        sort_by: u8,
        reversed: bool,
        grid: bool,
        // How large the pictures are in this layout, in points.
        size: f32,
        // How many there are, how many of them are folders, and how many without the filter.
        rows: usize,
        folders: usize,
        of: usize,
        // Empty: everything the viewer has open is listed.
        folder: String,
        // What that's called: the folder, the archive, or the album.
        title: String,
        // How many rows are selected, and another number with every change of which.
        selected: usize,
        selection: u64,
        // What the button for browse_view_picked says, and whether there's anything to view.
        // What to say below the list instead of the numbers: the name that is being typed.
        typed: String,
        opens: String,
        can_view: bool,
        // Nothing to show yet, or the rows are still the old ones.
        reading: bool,
        pending: bool,
        trouble: String,
        // Blaze isn't allowed to look in there, which can be changed in the Mac's settings.
        not_allowed: bool,
        // The address that brings back the network drive that this folder is on. Empty: it isn't that.
        connect: String,
        can_go_back: bool,
        can_go_forward: bool,
        can_go_up: bool,
        // -1: none.
        focus: i64,
        top: i64,
        // The item in the viewer, so that the mark goes along with it.
        on_screen: i64,
        has_keys: bool,
        checked: usize,
        checked_hidden: usize,
        // What's on screen isn't among the rows.
        away: bool,
        // 0: only what the viewer has, so there are no others. 1: the files Blaze can show. 2: all files.
        lists: u8,
        // What to say in place of the rows when there are none, and whether a button there lists all files.
        empty: String,
        offers_all_files: bool,
    }

    #[swift_bridge(swift_repr = "struct")]
    struct BrowseKindFfi {
        media: u8,
        count: usize,
        listed: bool,
        // Whether the viewer can stop on it, and whether it does.
        has_eye: bool,
        viewed: bool,
    }

    #[swift_bridge(swift_repr = "struct")]
    struct BrowseTreeRowFfi {
        name: String,
        path: String,
        depth: u32,
        expanded: bool,
        loading: bool,
        has_children: bool,
        // The folder that's listed.
        here: bool,
        is_archive: bool,
    }

    #[swift_bridge(swift_repr = "struct")]
    struct BrowseAtFfi {
        version: u64,
        row: i64,
    }

    // Whether another program may open a file. title "": nothing's being asked any more. open "": it isn't opened from here.
    #[swift_bridge(swift_repr = "struct")]
    struct ElsewhereFfi {
        title: String,
        text: String,
        open: String,
        show: String,
    }

    // The files that are viewed together. name "": there are none.
    #[swift_bridge(swift_repr = "struct")]
    struct BrowseViewingFfi {
        name: String,
        here: bool,
        folders: usize,
        says: String,
        from: String,
    }

    // All checked files, for their entry in the sidebar, and what a menu's Check would do: with how many selected files, and whether
    // all of those are checked already.
    #[swift_bridge(swift_repr = "struct")]
    struct BrowseCheckedFfi {
        count: usize,
        here: bool,
        folders: usize,
        picked: usize,
        picked_checked: bool,
    }

    // The bar for the checked files at the foot of the list (task #396). `says` is empty when there's none.
    #[swift_bridge(swift_repr = "struct")]
    struct BrowseCheckedBarFfi {
        says: String,
        here: bool,
        can: bool,
        moves: String,
        copies: String,
        trash: String,
    }

    // The address bar (task #380): a folder of the path, and the field for typing one.
    #[swift_bridge(swift_repr = "struct")]
    struct BrowseStepFfi {
        name: String,
        path: String,
        opens: bool,
        archive: bool,
    }

    #[swift_bridge(swift_repr = "struct")]
    struct BrowseAddressFfi {
        open: bool,
        openings: u64,
        version: u64,
        text: String,
        offers: usize,
        chosen: i64,
        trouble: String,
        // "Looking for this folder…" while a drive takes its time, or "".
        looking: String,
    }

    #[swift_bridge(swift_repr = "struct")]
    struct BrowseFollowFfi {
        version: u64,
        here: i64,
        focus: i64,
    }

    #[swift_bridge(swift_repr = "struct")]
    struct BrowseRowFfi {
        name: String,
        is_folder: bool,
        folder: String,
        // The next command is about it. There can be several.
        selected: bool,
        checked: bool,
        here: bool,
        // How many open folders it's in, and whether it's one itself.
        depth: u32,
        is_open: bool,
        // Others are packed in it. It has an icon and no picture.
        is_archive: bool,
        // -1: not known.
        size: i64,
        // A folder of which not everything could be read: it's larger than that.
        more: bool,
        // How much somebody would see in this folder. -1: not known, or a file.
        count: i64,
        // Seconds since 1970, or 0.
        modified: f64,
    }

    // The dialog for renaming many files (task #369), around its list. shown false: there's none.
    #[swift_bridge(swift_repr = "struct")]
    struct RenameViewFfi {
        shown: bool,
        version: u64,
        title: String,
        place: String,
        rows: usize,
        marked: usize,
        only_marked: String,
        trouble: String,
        status: String,
        button: String,
        can_go: bool,
        settled: bool,
    }

    // One row of it. `folders` has a slash after each. A name with an added number is in three parts.
    #[swift_bridge(swift_repr = "struct")]
    struct RenameRowFfi {
        old: String,
        folders: String,
        head: String,
        number: String,
        tail: String,
        word: String,
        sentence: String,
        stays: bool,
        changes: bool,
    }

    // What the host draws over the letterbox when an archive **door** is presented
    // (task #105) — a mirror of `blaze_app_core::app_core::DoorCard`, plus the `visible` flag
    // its `Option` can't cross as. Semantic fields only: the artwork is a static asset the
    // host pulls once (`door_art_*`), never cloned into a per-pump snapshot.
    #[swift_bridge(swift_repr = "struct")]
    struct DoorCardFfi {
        // False on anything but a door — the other fields are then empty.
        visible: bool,
        // The ZIP's FILE_ID.DIZ as a picture (task #173): a number that's another for
        // another picture, and 0 without one. The pixels are fetched with `door_diz_*`
        // only when it changes.
        diz: u64,
        // The full file name, e.g. `wedding-photos.zip`; the host middle-elides to fit and
        // keeps the whole of it for the tooltip.
        name: String,
        // The heading, e.g. `ZIP Archive`.
        format: String,
        // The Open key, from the live keymap — never hard-code `P`, it is rebindable.
        shortcut: String,
    }

    // The current item's on-screen placement for the native video layer (task 79.9
    // phase 3) — the same geometry the wgpu still renderer uses, so the AVPlayerLayer
    // tracks Fit/Fill/Original + zoom + pan + rotation like a photo. x/y/w/h are physical
    // px, top-left origin; w/h are the *rotated* footprint; rotation is the CW quadrant
    // (0/1/2/3 = 0/90/180/270). valid = false before the renderer/fit exist.
    #[swift_bridge(swift_repr = "struct")]
    struct VideoPlacementFfi {
        valid: bool,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rotation: u8,
    }

    // A live progress snapshot for the shown dialog — poll via dialog_progress() each
    // pump while a Loading (fraction 0..1) or Scanning (found + current_dir) sheet is up.
    #[swift_bridge(swift_repr = "struct")]
    struct DialogProgressFfi {
        fraction: f32,
        found: u64,
        current_dir: String,
    }

    // The Settings window's flat form — a mirror of blaze_app_core::settings::Settings
    // (NS2 item 5). Encodings: scroll_action 0 pan / 1 zoom; scale_mode 0 fit / 1 fill /
    // 2 original; appearance_mode 0 system / 1 light / 2 dark (#46); startup_mode
    // 0 fullscreen / 1 windowed / 2 remember. max_fps rides in [1, refresh_hz]; at the
    // ceiling it means "uncapped" (stored 0). refresh_hz is out-only (the slider
    // ceiling); picker_dir "" = none. letterbox is the dark-theme fill, letterbox_light
    // the light-theme one (#46).
    #[swift_bridge(swift_repr = "struct")]
    struct SettingsFormFfi {
        start_speed: f32,
        ramp_secs: f32,
        max_fps: u32,
        refresh_hz: u32,
        hold_delay_ms: u32,
        scroll_action: u8,
        recursive: bool,
        scale_mode: u8,
        appearance_mode: u8,
        // 0 left / 1 center / 2 right (task #54).
        info_line_align: u8,
        // Info line: launch default + which fields show (task #54).
        show_image_info: bool,
        // Transparent toolbar (task #59): photo extends under a translucent glass toolbar.
        glass_toolbar: bool,
        info_show_folder: bool,
        info_show_filename: bool,
        info_show_resolution: bool,
        info_show_codec: bool,
        letterbox_r: u8,
        letterbox_g: u8,
        letterbox_b: u8,
        letterbox_light_r: u8,
        letterbox_light_g: u8,
        letterbox_light_b: u8,
        panel_opacity: u8,
        // The 3D model look (task #153): uncoloured models' colour, and `P`'s spin speed in
        // turns per minute (MODEL_SPIN_RPM_MIN..=MAX, in quarter steps).
        model_color_r: u8,
        model_color_g: u8,
        model_color_b: u8,
        // An OpenSCAD design's cut faces (task #171).
        model_cut_color_r: u8,
        model_cut_color_g: u8,
        model_cut_color_b: u8,
        model_spin_rpm: f32,
        startup_mode: u8,
        // 0 quit / 1 ask first / 2 leave full screen (task #244).
        esc_fullscreen: u8,
        // 0 ask first / 1 picture only / 2 with the original file (task #107).
        copy_photo: u8,
        // 0 conserve disk space / 1 automatic / 2 full quality (task #88).
        library_downloads: u8,
        // The dates going by while someone moves fast: 0 off / 1 system / 2 ISO / 3 month first /
        // 4 day first (tasks #268 and #273).
        passing_date: u8,
        slideshow_interval_secs: f64,
        deinterlace: bool,
        movie_night_mode: bool,
        // 0 waveform / 1 spectrogram (task #179).
        sound_picture: u8,
        continuous_episodes: bool,
        slideshow_motion: bool,
        cursor_auto_hide: u8,
        picker_fixed: bool,
        picker_dir: String,
        mute_live_audio: bool,
        // AI image description (task #44). `describe_backend`: 0 Auto / 1 Apple / 2 Local.
        // `describe_prompt` empty = the built-in instruction.
        describe_backend: u8,
        describe_endpoint: String,
        describe_model: String,
        describe_prompt: String,
        describe_max_tokens: u32,
        describe_auto: bool,
        speak_descriptions: bool,
    }

    // The Video tab's flat subtitle form — a mirror of blaze_app_core::subtitle::SubtitleStyle
    // (task #90.4).
    //
    // DELIBERATELY SEPARATE from SettingsFormFfi rather than 28 more fields on it. Three
    // reasons: that struct is already 37 fields; the preview needs the DRAFT style on
    // every slider tick, which would mean shipping all 65 fields per frame to render one
    // swatch; and the two panes then debounce independently.
    //
    // Every size is a % of VIEWPORT HEIGHT, never points — sized against the viewport it
    // reads the same on a 1x ultrawide and a 2x Studio, which is the whole point of a
    // legibility setting. The Swift side shows them as percentages; nothing converts to
    // pixels until `to_params`.
    //
    // Shapes swift-bridge forces: `font_family` "" = the system font (no Option<String>);
    // `shadow_on` + flat dx/dy/blur/rgba stands in for Option<Shadow>; every [u8; 4]
    // colour is four fields (no arrays cross).
    #[swift_bridge(swift_repr = "struct")]
    struct SubtitleStyleFfi {
        // "" = system font. Otherwise one of blaze_app_core::subtitle::FONT_CHOICES — a
        // curated shortlist, not an enumeration (owner call: fontdb finds ~1114 faces,
        // nearly all unusable as subtitles). The stored value is a NAME, so growing this
        // into a full picker later never invalidates a saved setting.
        font_family: String,
        // % of viewport height, as a fraction. The ONE size that is viewport-relative.
        size_pct: f32,
        picture_scale: f32,
        color_r: u8,
        color_g: u8,
        color_b: u8,
        // MASTER opacity 0..=1 — the whole subtitle faded as one object, NOT the text
        // colour's alpha (which stays out of the form and is preserved from the base).
        // Fading the glyphs alone makes them translucent onto their own outline, which
        // shows through and defeats the point.
        opacity: f32,
        // Every field below in px is on the REFERENCE_FONT_PX scale: stored as a fraction
        // of the real font size (so it holds its proportions as the text resizes) and
        // shown as the px it would be at the default text size, because "0.06" is not a
        // quantity anyone can picture. See blaze_app_core::subtitle's unit rule.
        outline_px: f32,
        outline_r: u8,
        outline_g: u8,
        outline_b: u8,
        outline_a: u8,
        // Option<Shadow>, flattened. `shadow_on` false = None; the rest keep their last
        // values so toggling a shadow off and on again doesn't forget how it was tuned.
        shadow_on: bool,
        shadow_dx_px: f32,
        shadow_dy_px: f32,
        shadow_blur_px: f32,
        shadow_r: u8,
        shadow_g: u8,
        shadow_b: u8,
        shadow_a: u8,
        // background_a 0 = no background: the alpha IS the on/off, so there is no toggle
        // that can disagree with the colour it guards.
        background_r: u8,
        background_g: u8,
        background_b: u8,
        background_a: u8,
        // SIGNED, from the video's bottom edge: 0 = on the edge, >0 up into the picture,
        // <0 DOWN INTO THE LETTERBOX (the owner's ask — the thing almost no player gets
        // right). See blaze_app_core::subtitle::place.
        vertical_offset_pct: f32,
        max_line_pct: f32,
        line_spacing: f32,
    }

    // The Test-connection result for the AI settings tab: reachability + a one-line
    // summary (model count, or the reason it failed). `ok` colors the line. `models` is the
    // served model ids (vision-capable first), newline-joined — the host splits it to fill
    // the Model picker (a plain String avoids a Vec across swift-bridge).
    #[swift_bridge(swift_repr = "struct")]
    struct ProbeResultFfi {
        ok: bool,
        message: String,
        models: String,
    }

    // The launch-preflight CLI parse outcome (task #78) — see `cli_preflight`.
    // proceed=false means: write `text` to stdout/stderr (per `use_stderr`) when the
    // process has a shell, alert only for a real error on a GUI launch, exit(exit_code).
    #[swift_bridge(swift_repr = "struct")]
    struct LaunchPreflightFfi {
        proceed: bool,
        text: String,
        use_stderr: bool,
        exit_code: i32,
    }

    // The native menu's check/enabled state — the mirror of contract::MenuState (scale:
    // 0 fit / 1 fill / 2 original; info: 0 hidden / 1 basic / 2 full-exif).
    // Where a tracker module's notes go, in points above the window's bottom. `key` is another number
    // whenever the rows are others, and 0 when there are none. No room for the card is -1.
    #[swift_bridge(swift_repr = "struct")]
    struct ModuleNotesFfi {
        key: u64,
        cell: usize,
        gap: usize,
        bottom: f32,
        card_bottom: f32,
        card_width: f32,
    }

    #[swift_bridge(swift_repr = "struct")]
    struct WaveformFrameFfi {
        valid: bool,
        // In points: its size, and how far its bottom is above the window's.
        width: f32,
        height: f32,
        bottom: f32,
        // The same for the title of what's playing.
        title_bottom: f32,
        over_cover: bool,
        colored: bool,
    }

    // A text file on the screen (task #173). Lines and columns, and colours as 0xRRGGBBAA.
    #[swift_bridge(swift_repr = "struct")]
    pub struct TextPageFfi {
        lines: u32,
        // How much of the first line is off the top already, from 0 to 1.
        off: f32,
        // The scroll bar's thumb, as parts of the bar.
        thumb_at: f64,
        thumb_size: f64,
        // Columns for the line numbers, with the space beside them. 0: none.
        margin: u32,
        // The text is set in a column of this width in the middle. 0: it begins at the left edge.
        measure: u32,
        // In the font of a DOS screen.
        dos: bool,
        widest: u32,
        font_size: f32,
        ligatures: bool,
        background: u32,
        foreground: u32,
        selection: u32,
        numbers: u32,
        stand_in: u32,
        found: u32,
        on_found: u32,
    }

    // What somebody looks for in the text.
    #[swift_bridge(swift_repr = "struct")]
    pub struct TextSearchFfi {
        // Somebody does.
        looks: bool,
        // From 1 on, or 0.
        at: usize,
        count: usize,
        more: bool,
        done: bool,
        covered: f64,
    }

    // The Text tab of the settings. 0 is automatic, 1 always and 2 never.
    #[swift_bridge(swift_repr = "struct")]
    pub struct TextSettingsFfi {
        size: f32,
        line_numbers: u8,
        wrap: u8,
        ligatures: bool,
    }

    // The lines on the screen and around it, for VoiceOver. Places are in UTF-16.
    #[swift_bridge(swift_repr = "struct")]
    pub struct TextAloudFfi {
        text: String,
        // Three for each line: where it begins in the text, its row in the file, and where in that it begins.
        lines: Vec<u64>,
        // The first line on the screen, and how many are there.
        first: u32,
        shown: u32,
        // The same place twice: nothing is selected.
        selected_from: u32,
        selected_to: u32,
    }

    // One line of it. Places are in UTF-16, as AppKit counts.
    #[swift_bridge(swift_repr = "struct")]
    pub struct TextLineFfi {
        // 0: none.
        number: u64,
        selected_from: u32,
        selected_to: u32,
        // The selection goes on over the line break.
        selected_past: bool,
        // The row it belongs to and where in it it begins, which is its name as long as the file is the same.
        row: u64,
        from: u32,
    }

    // Where the waveform's strip is, and what's around it (task #326). In points from the waveform's left edge.
    #[swift_bridge(swift_repr = "struct")]
    pub struct WaveformViewFfi {
        strip: f32,
        has_line: bool,
        line: f32,
        // The strip goes to the left by so much in a second.
        speed: f32,
        zoomed: bool,
        buttons: bool,
        closer: bool,
        beside: bool,
        stacked: bool,
        back_beside: bool,
    }

    #[swift_bridge(swift_repr = "struct")]
    struct MenuStateFfi {
        scale: u8,
        info_basic: bool,
        info_full: bool,
        panels_hidden: bool,
        hide_panels_enabled: bool,
        recursive: bool,
        show_archives: bool,
        show_audio: bool,
        // The kinds that the viewer stops on, as bits of `Media`.
        viewed: u32,
        code_by_folder: bool,
        // Whether there are audio files at all (task #179): they're still being built.
        has_audio: bool,
        play_folder: bool,
        fullscreen: bool,
        slideshow: bool,
        mute_live_audio: bool,
        subtitles: bool,
        compare_pin_enabled: bool,
        compare_pinned_here: bool,
        compare_toggle_enabled: bool,
        save_rotation_enabled: bool,
        export_enabled: bool,
        reveal_last_export_enabled: bool,
        reveal_enabled: bool,
        go_to_page_enabled: bool,
        file_actions_enabled: bool,
        cancel_scan_enabled: bool,
        undo_enabled: bool,
        undo_label: String,
        // What File > Permanently Delete Trashed Items says. Empty: there's nothing, so it's gray.
        trashed: String,
        space_toggles_video: bool,
        /// View ▸ Export Mode (task #89).
        export_mode: bool,
        /// What `[` / `]` do: 0 slideshow, 1 quality, 2 PNG compression, 3 nothing.
        step_keys: u8,
        /// The selection (task #259).
        selected_count: usize,
        selected_here: bool,
        selected_only: bool,
        selected_files: bool,
    }

    #[swift_bridge(swift_repr = "struct")]
    struct PdfPageKey {
        valid: bool,
        generation: u64,
        item: usize,
        page: u32,
    }

    extern "Rust" {
        type VideoBytes;
        fn video_bytes(&self) -> &[u8];
    }

    extern "Rust" {
        type ChapterInput;
        fn new_chapter_input() -> ChapterInput;
        fn add_chapter(&mut self, seconds: f64, title: &str);
    }
    extern "Rust" {
        type PdfTextInput;
        fn pdf_bytes(&mut self) -> &[u8];
        fn pdf_password(&self) -> String;
    }
    extern "Rust" {

        fn documentation_links() -> DocumentationLinks;

        // Renaming: the names of the choices below the list, "" after the last one; the signs in a field, three numbers for each (where, how long, and
        // what it is: 1 a field, 2 a folder, 3 a backslash, 4 one of several, 5 how often, 6 a place, 7 a function, 8 wrong, 20 and more a ( )); and
        // the common signs as lines, each with its meaning after a tab.
        // For tests: text files are part of the library, or not.
        fn text_switch(on: bool);
        fn text_enabled() -> bool;
        // Whether a page's picture is really in its folder. Asks the disk, so never on the main thread.
        fn page_picture_is_inside(folder: &str, picture: &str) -> bool;
        // Where each web address is in these words, in UTF-16, how long it is, and where it leads: "12 30 https://…".
        fn web_links(text: &str) -> Vec<String>;
        fn text_dos_font() -> Vec<u8>;
        fn rename_capitals(n: usize) -> String;
        fn rename_endings(n: usize) -> String;
        fn rename_signs(text: &str, kind: u8, find: &str, regex: bool) -> Vec<usize>;
        fn rename_common_signs() -> String;

        type AppCoreHandle;
        fn context_guide(&self) -> u8;
        fn pdf_page_key(&self) -> PdfPageKey;
        fn pdf_text_input(&self) -> Option<PdfTextInput>;

        #[swift_bridge(init)]
        fn new(width: u32, height: u32, scale: f32) -> AppCoreHandle;

        fn key_down(
            &mut self,
            key: &str,
            ctrl: bool,
            shift: bool,
            alt: bool,
            logo: bool,
            is_repeat: bool,
        );
        fn key_up(&mut self, key: &str);
        // Which key a press counts as for the shortcuts (task #343), and what it was when it's let go.
        fn key_pressed(
            &mut self,
            position: &str,
            printed: &str,
            command: bool,
            is_repeat: bool,
        ) -> String;
        fn key_released(&mut self, position: &str) -> String;
        // Does the core own this chord? The host consumes the event if so — see the impl:
        // it is how a bound ⌘ chord acts without AppKit beeping at the unmatched equivalent.
        fn key_is_bound(&self, key: &str, ctrl: bool, shift: bool, alt: bool, logo: bool) -> bool;
        fn key_passes_text(
            &self,
            key: &str,
            ctrl: bool,
            shift: bool,
            alt: bool,
            logo: bool,
        ) -> bool;
        fn copy_folder_path(&mut self, folder: &str);
        fn focus_lost(&mut self);
        fn os_theme_changed(&mut self, dark: bool);
        fn tick(&mut self);
        fn next_effect(&mut self) -> Option<CoreEffectFfi>;
        fn open_path(&mut self, path: &str);
        fn open_paths(&mut self, paths: Vec<String>);
        fn save_panel_resolved(&mut self, request_id: u64, path: String);

        // Pointer + gestures (NS1 item 4) — same conventions as the winit shell:
        // physical px, top-left origin; pixel scrolls scaled by the backing factor.
        fn pointer_activity(&mut self);
        fn pointer_moved(&mut self, x: f32, y: f32);
        fn modifiers_changed(&mut self, ctrl: bool, shift: bool, alt: bool, logo: bool);
        fn mouse_left(&mut self, pressed: bool);
        fn scroll_lines(&mut self, x: f32, y: f32);
        fn scroll_pixels(&mut self, x: f32, y: f32);
        fn pinch(&mut self, delta: f32);
        fn scroll_touch(&mut self, touch: u8);
        fn twist(&mut self, degrees: f32);
        fn double_tap(&mut self);
        fn work_pending(&self) -> bool;
        fn toast(&mut self, msg: &str);
        // Finder has emptied the Trash for Blaze: nothing in it can be undone any more.
        fn album_title(&self) -> String;
        fn archive_title(&self) -> String;
        fn current_photo_path(&self) -> String;
        fn current_photo_is_elsewhere(&self) -> bool;
        fn current_photo_is_on_a_share(&self) -> bool;
        fn nav_is_held(&self) -> bool;
        fn live_sound_at(&self) -> f64;
        fn live_sound_runs(&self) -> bool;

        // The WriteClipboard payload accessors (marker effect + pull — see the field doc).
        // clipboard_text_toast BEFORE take_clipboard_text (the take consumes both).
        fn clipboard_text_toast(&self) -> String;
        fn take_clipboard_text(&mut self) -> String;
        fn take_clipboard_files(&mut self) -> Vec<String>;
        fn clipboard_image_width(&self) -> u32;
        fn clipboard_image_height(&self) -> u32;
        fn clipboard_image_profile(&self) -> Vec<u8>;
        fn clipboard_image_file(&self) -> String;
        fn clipboard_animation_type(&self) -> &'static str;
        fn take_clipboard_animation(&mut self) -> Vec<u8>;
        fn take_clipboard_image(&mut self) -> Vec<u8>;

        // The native menu (NS1 item 8): clicks in by Action id, state out by pull.
        fn menu_action(&mut self, id: &str);
        fn panel_action(&mut self, id: &str);
        // Toolbar hold-to-blaze (task #55): press-and-hold a nav/random button to blaze.
        fn begin_pointer_nav(&mut self, action_id: &str);
        fn end_pointer_nav(&mut self);
        fn menu_state(&self) -> MenuStateFfi;
        // The live slideshow interval, formatted for the macOS toolbar (task #55).
        // The slideshow has started what plays.
        fn slide_plays(&self) -> bool;
        fn slideshow_interval_display(&self) -> String;
        // Translucent glass-toolbar spike (task #59): the top inset the photo fits under.
        fn set_content_top_inset(&mut self, px: u32);
        // Motion state for the toolbar's Play-Animation button (task #55).
        fn current_has_motion(&mut self) -> bool;
        fn animation_playing(&self) -> bool;
        fn motion_playing(&self) -> bool;
        fn effective_letterbox_rgb(&self) -> u32;
        fn native_video_session_id(&self) -> u64;
        fn native_video_opened(&mut self, session_id: u64, duration_ms: i64, has_audio: bool);
        fn native_video_state_changed(&mut self, session_id: u64, state: u8);
        fn native_video_ended(&mut self, session_id: u64);
        fn native_video_seek_completed(&mut self, session_id: u64, generation: u64, finished: bool);
        fn native_video_failed(&mut self, session_id: u64, error: String, recoverable: bool);
        // Native player position + duration (seconds), reported each pump for the
        // session-only resume map (task #94.2).
        fn native_video_progress(
            &mut self,
            session_id: u64,
            position_secs: f64,
            duration_secs: f64,
        );
        fn video_session_active(&self) -> bool;
        fn live_session_shown(&self) -> bool;
        // Is a video on screen on EITHER backend (Native included) -- the Playback menu's
        // enable check. video_session_active() is false for MKV/WebM and would disable the
        // flyout for exactly the files that carry subtitle tracks.
        fn video_showing(&self) -> bool;
        fn set_native_chapters(&mut self, id: u64, input: ChapterInput);
        fn disc_menu_id(&self) -> u64;
        fn disc_title_count(&self) -> usize;
        fn disc_episode_count(&self) -> usize;
        fn disc_extras_start(&self) -> usize;
        fn disc_title_label(&self, row: usize) -> String;
        fn current_disc_title(&self) -> i64;
        fn play_disc_title(&mut self, deck: u64, row: usize);

        fn chapter_menu_id(&self) -> u64;
        fn chapters_loading(&self) -> bool;
        fn chapter_count(&self) -> usize;
        fn chapter_menu_label(&self, row: usize) -> String;
        fn chapter_title(&self, row: usize) -> String;
        fn chapter_seconds(&self, row: usize) -> f64;
        fn chapter_index(&self) -> i32;
        fn chapter_at(&self, seconds: f64) -> i32;
        fn can_step_chapter(&self, forward: bool) -> bool;
        fn jump_chapter(&mut self, id: u64, row: usize);
        fn set_movie_bar_bounds(&mut self, left: f32, right: f32, inset: f32);
        fn movie_level(&self) -> u8;
        fn movie_gain(&self) -> f32;
        fn set_movie_level(&mut self, level: u8);
        fn playback_speed(&self) -> f32;
        fn set_playback_speed(&mut self, speed: f32);
        fn playback_speeds() -> Vec<f32>;
        // Connect to Server: what an address says, as JSON, whether a text in Browse's bar is one, and what to say when macOS hasn't connected to it.
        fn server_place(text: &str) -> String;
        fn is_server_address(text: &str) -> bool;
        // The network drives that are connected: a path and what the system says it comes from, in turns.
        fn browse_shares_are(&mut self, drives: Vec<String>);
        fn browse_pin_is_away(&self, i: usize) -> bool;
        fn server_refused(status: i32, text: &str) -> String;
        fn playback_speed_label(speed: f32) -> String;
        fn media_name(media: u8) -> String;
        // The key a press counts as for the shortcuts (task #343), without a core: the Shortcuts editor.
        fn shortcut_key_name(position: &str, printed: &str, command: bool) -> String;
        fn video_controls_session_id(&self) -> u64;
        fn media_session_id(&self) -> u64;
        fn video_session_elapsed_secs(&self) -> f64;
        fn video_clip_secs(&self) -> f64;
        fn video_session_duration_secs(&self) -> f64;
        fn video_shows_pause(&self) -> bool;
        fn video_session_playing(&self) -> bool;
        fn video_scrub_fraction(&mut self, frac: f32, preview: bool, held: bool);
        fn end_video_scrub(&mut self);
        // Session-video audio (task #84 §7, plan §7/1E): the FFmpeg decoder is
        // owned OFF the main actor behind a usize pointer — the host opens it via
        // open_stashed_session_audio() (input stashed Rust-side by StartVideoAudio)
        // on its serial feeder queue, drives it through the session_audio_*(ptr,…)
        // free functions, and frees it exactly once. session_audio_state(ptr)
        // returns 0 Ok / 1 Eof / 2 Failed so a decode error is distinct from EOF.
        // Only the clock sample still rides the core handle (main-actor, cheap).
        fn open_stashed_session_audio(session_id: u64) -> usize;
        fn session_audio_rate(ptr: usize) -> u32;
        fn session_audio_length(ptr: usize) -> f64;
        fn session_audio_channels(ptr: usize) -> u32;
        // Audio track selection (task #99). set_track re-opens IN PLACE, so the pointer
        // stays valid; false = the switch failed and the old track is still playing (a
        // failed switch must cost the choice, not the sound). stream_index reports what is
        // ACTUALLY playing -- the picker's tick reads this rather than re-deriving the
        // policy, so it can never disagree with what you hear. After a true, the caller
        // must rebuild its format: rate/channels differ between tracks.
        fn session_audio_set_track(ptr: usize, track: usize) -> bool;
        fn session_audio_stream_index(ptr: usize) -> i64;
        fn session_audio_read(ptr: usize, max_frames: u32) -> Vec<f32>;
        fn session_audio_state(ptr: usize) -> u8;
        fn session_audio_seek(ptr: usize, secs: f64) -> f64;
        fn session_audio_set_speed(ptr: usize, speed: f32, heard: f64) -> f64;
        fn session_audio_turn(ptr: usize, speed: f32, at: i64, instead: bool) -> Vec<f64>;
        fn session_audio_free(ptr: usize);
        // Sample-buffer video demux (video-overhaul Phase 3): the host opens the
        // FFmpeg demuxer via open_stashed_demux(session_id) (input stashed Rust-side by
        // PlaySampleBuffer) on its serial reader queue, reads the format-description
        // facts once, then pulls compressed packets to enqueue into an
        // AVSampleBufferDisplayLayer. demux_read_packet advances + caches the packet's
        // timing/keyframe flags (read via demux_packet_*); demux_state is 0 Ok/1 Eof/2
        // Failed. Freed exactly once via demux_free.
        fn open_stashed_demux(session_id: u64) -> usize;
        fn demux_codec(ptr: usize) -> u8;
        fn demux_width(ptr: usize) -> u32;
        fn demux_height(ptr: usize) -> u32;
        fn demux_time_base_num(ptr: usize) -> i32;
        fn demux_time_base_den(ptr: usize) -> i32;
        fn demux_fps(ptr: usize) -> f64;
        fn demux_duration_secs(ptr: usize) -> f64;
        fn demux_start_time_units(ptr: usize) -> i64;
        fn demux_rotation(ptr: usize) -> i32;
        fn demux_nal_length_size(ptr: usize) -> u8;
        fn demux_length_prefixed(ptr: usize) -> bool;
        fn demux_has_audio(ptr: usize) -> bool;
        fn demux_extradata(ptr: usize) -> Vec<u8>;
        fn demux_dovi_atom(ptr: usize) -> Vec<u8>;
        fn demux_dovi_box(ptr: usize) -> Vec<u8>;
        fn demux_dovi_profile(ptr: usize) -> u8;
        fn demux_read_packet(ptr: usize) -> Vec<u8>;
        fn demux_packet_pts(ptr: usize) -> i64;
        fn demux_packet_dts(ptr: usize) -> i64;
        fn demux_packet_duration(ptr: usize) -> i64;
        fn demux_packet_is_key(ptr: usize) -> bool;
        fn demux_state(ptr: usize) -> u8;
        fn demux_seek(ptr: usize, secs: f64);
        fn demux_free(ptr: usize);
        fn video_audio_clock(
            &mut self,
            session_id: u64,
            state: u8,
            position_secs: f64,
            latency_secs: f64,
            speed: f32,
        );
        fn context_menu(&mut self);

        // The native Help panel (task #54, mac-first): on a PanelsChanged marker call
        // help_refresh(), then read help_visible() and the indexed help_row_* accessors
        // to (re)build the SwiftUI Help view.
        fn help_refresh(&mut self);
        fn help_visible(&self) -> bool;
        fn help_row_count(&self) -> usize;
        fn help_row_is_header(&self, i: usize) -> bool;
        fn help_row_text(&self, i: usize) -> String;
        fn help_row_shortcut(&self, i: usize) -> String;

        // The subtitle track picker (task #99): subtitle_picker_refresh() as the popover /
        // the Playback > Subtitles flyout opens, then read the indexed accessors. Row i is
        // the argument select_subtitle_track takes. Row 0 is always Off (a real choice), so
        // a count of 1 means "this file has no readable subtitle tracks" -- but only once
        // subtitle_tracks_known() is true; before that, 0 rows means "still reading".
        fn subtitle_picker_refresh(&mut self);
        fn subtitle_track_count(&self) -> usize;
        fn subtitle_track_label(&self, i: usize) -> String;
        fn subtitle_track_active(&self, i: usize) -> bool;
        fn subtitle_tracks_known(&self) -> bool;
        fn subtitles_on(&self) -> bool;
        fn offers_song_words(&self) -> bool;
        fn song_words_place(&self) -> Vec<f32>;
        fn song_words(&self) -> String;
        fn select_subtitle_track(&mut self, i: usize);

        // The audio track picker (task #99). Same snapshot-then-read shape, but the TICK is
        // the host's to report: only it knows what is coming out of the speakers, so the
        // core formats and the host answers via set_active_audio_row. The two routes speak
        // different currencies -- ff_stream for the sample-buffer/FFmpeg route, av_plist for
        // AVPlayer -- so the host dispatches on whichever answers.
        fn audio_picker_refresh(&mut self);
        fn audio_track_count(&self) -> usize;
        fn audio_track_label(&self, i: usize) -> String;
        fn audio_track_active(&self, i: usize) -> bool;
        fn audio_track_ff_stream(&self, i: usize) -> i64;
        fn audio_track_av_plist(&self, i: usize) -> Vec<u8>;
        fn set_active_audio_row(&mut self, row: i64);
        fn choose_poster_audio(&mut self, row: usize) -> bool;
        fn audio_track_switched(&mut self, row: usize, ok: bool);

        // The native empty-state Open panel (task #54): its visibility, plus a generic
        // shortcut lookup by Action id for the welcome surface's tips.
        fn open_panel_visible(&self) -> bool;
        fn action_shortcut(&self, id: &str) -> String;
        fn toolbar_tip(&self, name: &str, id: &str) -> String;

        // The native Inspector (Details / Text / Describe tabs, task #54).
        fn inspector_visible(&self) -> bool;
        fn inspector_tab(&self) -> u8;
        fn inspector_tabs(&self) -> Vec<u8>;
        fn transcript_version(&self) -> u64;
        fn transcript_paragraphs(&self) -> Vec<String>;
        fn transcript_headings(&self) -> Vec<String>;
        fn transcript_speakers(&self) -> Vec<String>;
        fn speakers_offer(&self) -> u8;
        fn speakers_size(&self) -> u64;
        fn speakers_heard(&self) -> i32;
        fn toggle_speakers(&mut self);
        fn name_speaker(&mut self, voice: u32, name: String);
        fn transcript_status(&self) -> String;
        fn transcript_copy(&mut self);
        fn transcript_here(&self) -> Vec<u32>;
        fn transcript_go(&mut self, paragraph: u32, offset: u32);
        fn transcript_find(&mut self, what: String) -> usize;
        fn transcript_places(&self) -> Vec<String>;
        fn transcript_go_to_place(&mut self, place: usize);
        fn transcript_item(&self) -> String;
        fn transcript_progress(&self) -> f64;
        fn transcription_language(&self) -> String;
        fn transcription_language_chosen(&self) -> String;
        fn set_transcription_language(&mut self, language: String);
        fn transcript_trouble(&self) -> bool;
        fn transcript_tracks(&self) -> Vec<String>;
        fn transcript_choose(&mut self, track: i32);
        fn inspector_show_tab(&mut self, tab: u8);
        fn inspector_close(&mut self);
        fn inspector_refresh(&mut self);
        fn inspector_row_count(&self) -> usize;
        fn inspector_row_kind(&self, i: usize) -> u8;
        fn inspector_row_a(&self, i: usize) -> String;
        fn inspector_row_b(&self, i: usize) -> String;
        fn inspector_go(&mut self, i: usize);
        // Per-row inline actions (task #137) — a generation Section heading's Copy buttons.
        fn inspector_row_action_count(&self, i: usize) -> usize;
        fn inspector_row_action_label(&self, i: usize, j: usize) -> String;
        fn inspector_row_action_id(&self, i: usize, j: usize) -> String;
        // Each tool by itself (task #351): 0 Details, 1 Text, 2 Describe, 3 Transcript. Nothing calls these yet.
        fn tools_present(&mut self, on_screen: u8, by_command: u8);
        fn tools_present_one_panel(&mut self);
        fn tool_on_screen(&self, tool: u8) -> bool;
        fn tool_version(&self, tool: u8) -> u64;
        fn tool_refresh(&mut self, tool: u8) -> bool;
        fn tool_row_count(&self, tool: u8) -> usize;
        fn tool_row_kind(&self, tool: u8, i: usize) -> u8;
        fn tool_row_a(&self, tool: u8, i: usize) -> String;
        fn tool_row_b(&self, tool: u8, i: usize) -> String;
        fn tool_go(&mut self, tool: u8, i: usize);
        fn tool_row_action_count(&self, tool: u8, i: usize) -> usize;
        fn tool_row_action_label(&self, tool: u8, i: usize, j: usize) -> String;
        fn tool_row_action_id(&self, tool: u8, i: usize, j: usize) -> String;
        fn tool_transcript_version(&self) -> u64;
        fn tool_transcript_trouble(&self) -> bool;

        // The native folder tree (⇧F, task #54) — Finder browser (disk) / v1 flat (archive).
        fn tree_visible(&self) -> bool;
        fn tree_uses_fs(&self) -> bool;
        fn tree_refresh(&mut self);
        fn tree_is_library(&self) -> bool;
        fn tree_row_album(&self, i: usize) -> u8;
        fn burst_parent(&self) -> String;
        fn tree_row_own_album(&self, i: usize) -> String;
        fn tree_row_folder(&self, i: usize) -> String;
        fn tree_take_reveal(&mut self) -> i64;
        fn name_album(&mut self, album: String);
        fn naming(&self) -> String;
        fn album_named(&mut self, title: String);
        fn key_of_place(&self, place: &str, is_album: bool) -> i64;
        fn keys_of_places_stamp(&self) -> u64;
        fn set_key_of_place(&mut self, place: &str, is_album: bool, slot: i64);
        fn empty_album(&self) -> String;
        fn set_waker(&mut self, call: usize);
        fn pretend_film(&self, id: &str, motion: bool) -> String;
        fn tree_row_count(&self) -> usize;
        fn tree_version(&self) -> u64;
        fn tree_current_row(&self) -> i64;
        fn tree_row_depth(&self, i: usize) -> u32;
        fn tree_row_name(&self, i: usize) -> String;
        fn tree_row_is_current(&self, i: usize) -> bool;
        fn tree_row_is_up(&self, i: usize) -> bool;
        fn tree_row_has_children(&self, i: usize) -> bool;
        fn tree_row_is_archive(&self, i: usize) -> bool;
        fn tree_row_expanded(&self, i: usize) -> bool;
        fn tree_row_loading(&self, i: usize) -> bool;
        // Browse (task #260).
        fn browse_show(&mut self, on: bool);
        fn browse_toggle(&mut self);
        // The app has launched, and has heard by now of whatever it was started with.
        fn started_with_nothing(&mut self);
        // Blaze is the app in front again: files may have come, or gone, meanwhile.
        fn came_to_front(&mut self);
        // What macOS says about a drive, by its path: it has gone, also torn away, or it's there.
        fn a_drive_has_gone(&mut self, at: String);
        fn a_drive_has_come(&mut self, at: String);
        // Esc in the filter's field: what's typed goes first, and with nothing in it Blaze quits as by the photo.
        fn browse_escape(&mut self);
        // Files dropped on a folder, from Browse or another program. how: 0 as usual (moved on the same drive, copied from another), 1 move,
        // 2 copy. The first says what it would do, for the pointer (0 nothing, 1 move, 2 copy), and asks no drive.
        fn browse_put_does(&self, files: Vec<String>, folder: &str, how: u8) -> u8;
        fn browse_put(&mut self, files: Vec<String>, folder: &str, how: u8, ours: bool) -> bool;
        // The clipboard's files, after PasteFiles. A folder has a slash at its end.
        fn browse_put_checked_titles(&self, into: &str) -> Vec<String>;
        fn browse_put_checked_to(&self) -> String;
        fn browse_put_checked(&mut self, into: &str, moving: bool) -> bool;
        fn browse_checked_bar(&self) -> BrowseCheckedBarFfi;
        fn browse_put_checked_here(&mut self, moving: bool) -> bool;
        fn browse_trash_checked(&mut self);
        fn browse_paste(&mut self, files: Vec<String>, moving: bool, ours: bool) -> bool;
        // Whether the column with the places and folders is beside the list. Remembered.
        fn browse_sidebar(&self) -> bool;
        fn browse_set_sidebar(&mut self, on: bool);
        fn browse_view(&self) -> BrowseViewFfi;
        fn browse_click(&mut self, version: u64, row: usize) -> bool;
        fn browse_set_open(&mut self, version: u64, row: usize, open: bool) -> bool;
        fn browse_show_current(&mut self);
        fn browse_path(&self, row: usize) -> String;
        fn browse_tree_count(&self) -> usize;
        fn browse_tree_row(&self, row: usize) -> BrowseTreeRowFfi;
        fn browse_pin_count(&self) -> usize;
        fn browse_pin_at(&self, number: usize) -> String;
        fn browse_pin(&mut self, folder: &str, at: i64) -> bool;
        fn browse_unpin(&mut self, folder: &str) -> bool;
        fn browse_tree_toggle(&mut self, folder: &str);
        fn browse_tree_up(&mut self);
        fn browse_row(&self, row: usize) -> BrowseRowFfi;
        fn browse_tile_key(&self, row: usize) -> u64;
        fn browse_tile_width(&self, row: usize) -> u32;
        fn browse_tile_height(&self, row: usize) -> u32;
        fn browse_tile_rgba(&self, row: usize) -> Vec<u8>;
        fn browse_in_view(&mut self, version: u64, first: usize, last: usize, pixels: u32);
        fn browse_sizes_in_sight(&mut self, are: bool);
        fn browse_set_filter(&mut self, text: &str);
        // Which kinds of files are listed, and which ones the viewer stops on (task #290).
        fn browse_kind_count(&self) -> usize;
        fn browse_kind(&self, number: usize) -> BrowseKindFfi;
        fn browse_only(&self) -> i32;
        fn browse_hides_some(&self) -> bool;
        fn browse_list_kind(&mut self, media: u8, on: bool);
        fn browse_list_only(&mut self, media: u8);
        fn browse_list_all(&mut self, all: bool);
        fn browse_set_all_files(&mut self, all: bool);
        fn view_kind(&mut self, media: u8, on: bool);
        // 0 by the folder, 1 always, 2 never.
        fn code_shown(&self) -> u8;
        fn set_code_shown(&mut self, code: u8);
        fn browse_set_sort(&mut self, by: u8, reversed: bool);
        fn browse_set_grid(&mut self, grid: bool, columns: usize);
        fn browse_set_size(&mut self, size: f32);
        fn browse_open_found(&mut self);
        fn browse_enter_rows(&mut self);
        fn browse_took_key(&self) -> bool;
        fn browse_gives_way_to(&mut self, id: &str);
        fn browse_least_size(&self, grid: bool) -> f32;
        fn browse_most_size(&self, grid: bool) -> f32;
        fn browse_to(&mut self, folder: &str);
        fn browse_all_open(&mut self);
        fn browse_up(&mut self) -> bool;
        fn browse_back(&mut self) -> bool;
        fn browse_forward(&mut self) -> bool;
        fn browse_refresh(&mut self);
        // The folders whose changes by other programs the host hears of from the Mac (task #362).
        fn browse_watched_count(&self) -> usize;
        fn browse_watched_at(&self, i: usize) -> String;
        fn browse_folder_changed(&mut self, folder: String);
        fn browse_open(&mut self, version: u64, row: usize) -> bool;
        fn browse_view_folder(&mut self, version: u64, row: i64) -> bool;
        // Several selected rows (task #361). Runs of rows are pairs: the first one, and how many.
        // Whether the rows are still these, without making a whole view for the answer.
        fn browse_has(&self, version: u64) -> bool;
        fn browse_pick_toggle(&mut self, version: u64, row: usize) -> bool;
        fn browse_through(&mut self, version: u64, row: usize) -> bool;
        fn browse_pick_none(&mut self);
        fn browse_begin_box(&mut self);
        fn browse_pick_rows(&mut self, version: u64, runs: Vec<usize>, keep: bool) -> bool;
        fn browse_selected_rows(&self) -> Vec<usize>;
        // The paths of what's selected, in order, each with a zero after it.
        fn browse_picked(&self) -> String;
        fn browse_pick_checked(&mut self);
        fn browse_view_picked(&mut self) -> bool;
        // Rename and New Folder (task #360). Empty: it's begun. Otherwise why not, in words for the person.
        fn browse_name_begins(&mut self, version: u64, row: usize);
        fn browse_rename(&mut self, version: u64, row: usize, name: &str) -> String;
        fn browse_new_folder(&mut self) -> String;
        // The row whose name somebody wants to type, once: after Rename, and for a new folder as soon as it's listed. Ask after
        // each PanelsChanged. row -1: none.
        fn browse_name_picked(&mut self);
        fn browse_name_now(&mut self) -> BrowseAtFfi;
        // Move to Trash in a row's right-click menu: what's selected goes, as after Command-Delete, with its question for more than one.
        // And how many files and folders that is, as the question counts them.
        fn browse_trash_picked(&mut self);
        fn browse_trash_count(&self) -> usize;
        fn browse_aim(&mut self, version: u64, row: usize) -> u64;
        fn browse_aimed_count(&self) -> usize;
        fn browse_trash_aimed(&mut self, aim: u64);
        // Whether there's a folder among them.
        fn browse_picks_folders(&self) -> bool;
        // Renaming many files (task #369). Rename on several rows and Advanced Rename open it for what's selected, and the dialog comes as
        // ShowDialog("rename_many"). way 0: a in place of b's... see rename.rs. The questions come as ShowDialog("rename_question") and
        // ("rename_interrupted") with dialog_message.
        fn browse_rename_picked(&mut self);
        // How large the selected folders and files are together (task #365). The numbers come into the list, and a message says them.
        fn browse_calculate_sizes(&mut self);
        fn rename_view(&self) -> RenameViewFfi;
        fn rename_row(&self, n: usize, marked: bool) -> RenameRowFfi;
        // `choices`: 1 to skip duplicates, plus 2 times the number of the capitals, plus 16 times that of the endings.
        fn rename_replace(
            &mut self,
            find: &str,
            with: &str,
            regex: bool,
            capitals: bool,
            choices: usize,
        );
        fn rename_add(&mut self, text: &str, after: bool, choices: usize);
        fn rename_number(&mut self, name: &str, start: u64, digits: usize, choices: usize);
        fn rename_pattern(&mut self, text: &str, choices: usize);
        // Three numbers for each: where, how long, and which ( ) found it, 0 for all of it. In UTF-16, as Swift counts.
        fn rename_spots(&self, n: usize, new: bool) -> Vec<usize>;
        // Lines of a group, an id, a label and an example, with tabs between them. And of a name and a pattern.
        fn rename_fields(&self, text: &str) -> String;
        fn rename_presets(&self) -> String;
        // A pattern as pieces, and back: lines of a kind (t, f or r), and then the text, or a field's digits, what to do without it (0 leave
        // it out with the text after it, 1 the file stays, 2 its name now, 3 leave out only the field) and its id.
        fn rename_pieces(&self, text: &str) -> String;
        fn rename_join(&self, pieces: &str) -> String;
        // The rows' numbers as listed, or sorted by 1 the name now, 2 the new one, 3 the mark; marked: only those with one. Copy has a line for
        // each. Show has the viewer show that file.
        fn rename_order(&self, marked: bool, by: u8, down: bool) -> Vec<usize>;
        fn rename_copy(&self, rows: Vec<usize>, only_new: bool) -> String;
        fn rename_show(&mut self, n: usize);
        // ShowDialog("name_file"): the name of the file on screen, and the new one. That returns why it can't be, or has closed the dialog.
        fn file_to_name(&self) -> String;
        // The File menu's commands that change files, and which files they're about: "id\ttitle\t1" in each line.
        fn file_commands(&self) -> String;
        fn name_file(&mut self, name: &str) -> String;
        fn rename_go(&mut self);
        fn rename_cancel(&mut self);
        // 0 skip, 1 skip all others with the same problem, 2 try again, 3 stop.
        fn rename_answer(&mut self, answer: u8);
        // 0 put the old names back, 1 finish, 2 leave it as it is.
        fn rename_after_crash(&mut self, choice: u8);
        // program "": none is set. starts: the system knows that opening it starts something.
        fn elsewhere_question(&self, program: &str, starts: bool) -> ElsewhereFfi;
        // 0 open it, 1 show it in Finder, 2 neither.
        fn elsewhere_answer(&mut self, answer: u8, starts: bool);
        // The card of a selected file that Blaze can't show. Another number: it says something else, or is gone.
        fn other_card_seq(&self) -> u64;
        fn other_card_path(&self) -> String;
        fn other_card(&self, program: &str, starts: bool) -> String;
        fn other_card_picture(&self) -> Vec<u8>;
        fn other_card_picture_width(&self) -> u32;
        fn other_card_open(&mut self, program: &str, starts: bool);
        // The button beside View Folder that leads to the viewer's place, with the eye and this name ("": they're together), and the folder in
        // the tree that has the eye ("": none).
        fn browse_viewed_tip(&self) -> String;
        fn browse_go_to_viewed(&self) -> String;
        // The tooltip of the button beside it, View.
        fn browse_opens_tip(&self) -> String;
        fn browse_eye_in_tree(&self) -> String;
        // The section Viewing at the top of the sidebar: its row, and the row's x. A click on the row is browse_all_open.
        fn browse_viewing(&self) -> BrowseViewingFfi;
        fn browse_close_viewing(&mut self);
        fn browse_checked_files(&self) -> BrowseCheckedFfi;
        fn browse_step_count(&self) -> usize;
        fn browse_step(&self, i: usize) -> BrowseStepFfi;
        fn browse_to_above(&mut self, folder: String);
        fn browse_open_address(&mut self);
        fn browse_close_address(&mut self);
        fn browse_address(&self) -> BrowseAddressFfi;
        fn browse_address_offer(&self, i: usize) -> String;
        fn browse_address_typed(&mut self, text: String);
        fn browse_address_move(&mut self, back: bool);
        fn browse_address_complete(&mut self) -> String;
        fn browse_address_go(&mut self);
        fn browse_address_pick(&mut self, i: usize);
        fn browse_to_checked(&mut self);
        fn browse_check_picked(&mut self);
        fn uncheck_all_files(&mut self);
        // Where the photo on screen is, and the selected row. For every frame, also while a key is held. -1: none.
        fn browse_follow(&self) -> BrowseFollowFfi;
        // Why nothing can be called that, or empty. Whether the name is taken turns out later.
        fn browse_name_trouble(&self, name: &str) -> String;
        fn browse_focus(&mut self, version: u64, row: usize) -> bool;
        fn browse_scrolled(&mut self, version: u64, row: usize);
        fn browse_check(&mut self, version: u64, row: usize, through: bool) -> bool;
        fn browse_take_keys(&mut self, take: bool);
        // Before `key_down`: a letter typed in the list leads to a name (task #384). True: the list has taken it.
        fn browse_type(
            &mut self,
            key: &str,
            ctrl: bool,
            shift: bool,
            alt: bool,
            logo: bool,
            prints: &str,
            is_repeat: bool,
        ) -> bool;
        // The Thumbnails strip (task #83).
        fn thumbs_visible(&self) -> bool;
        fn left_tab(&self) -> u8;
        fn thumb_count(&self) -> usize;
        fn thumb_current(&self) -> i64;
        fn thumb_dirty(&self) -> u64;
        fn thumb_gen(&self, i: usize) -> u64;
        fn thumb_width(&self, i: usize) -> u32;
        fn thumb_height(&self, i: usize) -> u32;
        fn thumb_rgba(&self, i: usize) -> Vec<u8>;
        fn thumb_name(&self, i: usize) -> String;
        fn thumb_day(&self, i: usize) -> String;
        fn thumb_archive(&self, i: usize) -> bool;
        fn thumb_text(&self, i: usize) -> bool;
        fn thumb_badge(&self, i: usize) -> u8;
        fn thumb_burst(&self, i: usize) -> usize;
        fn thumb_rotation(&self, i: usize) -> u8;
        fn thumb_failed(&self, i: usize) -> bool;
        fn thumb_away(&self, i: usize) -> bool;
        fn thumb_items(&self) -> Vec<usize>;
        fn selection_changes(&self) -> u64;
        // How many the commands mean, in other folders, too. The panel's Checked view shows only those of its own folder, and the words say how many of them
        // are in others.
        fn selection_count(&self) -> usize;
        fn selection_count_in_panel(&self) -> usize;
        fn checked_elsewhere_words(&self) -> String;
        fn selection_only(&self) -> bool;
        fn selection_count_shown(&self) -> bool;
        fn point_at_count(&mut self, on: bool);
        fn kind_here(&self) -> String;
        fn selection_has_files(&self) -> bool;
        fn selection_words(&self) -> String;
        fn selected_here(&self) -> bool;
        fn thumb_selected(&self, i: usize) -> bool;
        fn thumb_select(&mut self, i: usize, through: bool);
        fn show_only_selected(&mut self, only: bool);
        fn sort_selected(&mut self, slot: u8);
        fn thumb_click(&mut self, i: usize);
        fn thumbs_set_viewport(
            &mut self,
            vis_lo: usize,
            vis_hi: usize,
            over_lo: usize,
            over_hi: usize,
        );
        fn thumbs_user_scrolled(&mut self);
        fn thumb_scroll_item(&self) -> i64;
        fn thumb_scroll_gen(&self) -> u64;
        fn take_thumb_scroll(&mut self);
        fn thumbs_scroll_done(&mut self, gen: u64);
        fn tree_row_count_badge(&self, i: usize) -> i64;
        fn tree_row_has_target(&self, i: usize) -> bool;
        fn tree_current_path(&self) -> String;
        fn breadcrumb_path(&self) -> String;
        fn breadcrumb_archive(&self) -> String;
        fn tree_activate(&mut self, i: usize);
        // Open a folder by absolute path — the Thumbnails breadcrumb (task #129). Same
        // folder-open as the tree for disk paths. Archive steps re-scope in memory.
        fn open_tree_folder(&mut self, path: &str);
        fn tree_toggle(&mut self, i: usize);

        // The NS2 dialog seam: payload pulls (after a ShowDialog marker), the
        // DialogResolved results (one entry point per user gesture), the live progress
        // snapshot, and the Settings form round-trip.
        fn dialog_message(&self) -> String;
        // Whether the "confirm" question is about the Trash, where Undo reaches, or for good.
        fn dialog_confirm_to_trash(&self) -> bool;
        fn dialog_confirm_trashed(&self) -> bool;
        // What that question is about, when it's several: name, folder, size and the second it went (since 1970), between U+001F, and U+001E after each line.
        fn trashed_lines(&self) -> String;
        fn dialog_password_error(&self) -> String;
        fn dialog_dismissed(&mut self);
        fn dialog_closed(&mut self);
        fn dialog_confirm_answered(&mut self, confirmed: bool);
        fn dialog_quit_answered(&mut self, quit: bool, remember: bool);
        fn dialog_lose_selection_answered(&mut self, quit: bool);
        fn library_can_change(&self) -> bool;
        fn can_remove_from_album(&self) -> bool;
        fn library_delete_title(&self, which: usize) -> &'static str;
        fn newest_arrow(&self) -> u8;
        fn is_favorite_here(&self) -> bool;
        fn selected_are_favorites(&self) -> bool;
        fn album_slot_title(&self, slot: usize) -> String;
        fn library_changes_offered(&self) -> bool;
        fn album_slot_taken(&self, slot: usize) -> bool;
        fn set_album_slot(&mut self, slot: usize, album: String);
        fn new_album_for_key(&mut self, slot: usize, title: &str);
        fn clear_album_slots(&mut self);
        fn choosing_count(&self) -> usize;
        fn choosing_key(&self) -> String;
        fn read_album_choices(&mut self) -> usize;
        // 0 its id / 1 its name / 2 the folders it's in / 3 its key
        fn album_choice(&self, i: usize, what: u8) -> String;
        fn album_chosen(&mut self, id: String);
        fn new_album_named(&mut self, title: String);
        fn asks_about_selection(&mut self) -> bool;
        fn copy_failed(&mut self);
        fn copy_question_stands(&self) -> bool;
        fn dialog_copy_answered(&mut self, with_file: bool, remember: bool);
        fn menu_is_open(&mut self, open: bool);
        fn set_native_fullscreen(&mut self, on: bool, shortcut: String);
        fn password_submitted(&mut self, password: String);
        fn password_cancelled(&mut self);
        fn ask_submitted(&mut self, question: String);
        fn pdf_page_count(&self) -> usize;
        fn page_deck(&self) -> u64;
        fn submit_page(&mut self, deck: u64, page: usize);
        fn date_meant(&self, text: &str) -> String;
        fn dates_here(&self) -> String;
        fn submit_date(&mut self, deck: u64, text: &str);
        fn album_order(&self) -> u8;
        fn loading_cancelled(&mut self);
        fn scanning_cancelled(&mut self);
        fn scan_pill_visible(&self) -> bool;
        fn scan_pill_opening(&self) -> bool;
        fn scan_pill_name(&self) -> String;
        fn scan_pill_found(&self) -> i64;
        fn scan_pill_current(&self) -> String;
        fn scan_pill_cancel(&mut self);
        fn disc_notice_id(&self) -> u64;
        fn disc_notice_reason(&self) -> String;
        fn answer_disc_notice(&mut self, id: u64, browse: bool);
        fn settings_closed(&mut self);
        fn dialog_progress(&self) -> DialogProgressFfi;
        fn panel_opacity(&self) -> u8;
        fn set_keyboard(&mut self, table: &str);
        fn toast_visible(&self) -> bool;
        fn take_quit_failures(&mut self) -> String;
        fn library_changes_unsaved(&mut self) -> String;
        fn toast_message(&self) -> String;
        fn toast_icon(&self) -> u8;
        fn toast_seq(&self) -> u64;
        fn export_notice_visible(&self) -> bool;
        fn export_notice_message(&self) -> String;
        fn export_notice_seq(&self) -> u64;
        fn export_notice_hover(&mut self, hovering: bool);
        fn export_notice_undoes(&self) -> bool;
        fn export_notice_click(&mut self);
        fn export_panel_visible(&self) -> bool;
        fn export_refresh(&mut self);
        fn export_source_name(&self) -> String;
        fn export_source_frame(&self) -> String;
        fn export_source_dims(&self) -> String;
        fn export_source_size(&self) -> String;
        fn export_output_dims(&self) -> String;
        fn export_blocked(&self) -> String;
        fn export_can_export(&self) -> bool;
        fn export_format(&self) -> u8;
        fn export_format_count(&self) -> usize;
        fn export_format_code_at(&self, index: usize) -> u8;
        fn export_format_label_at(&self, index: usize) -> String;
        fn export_has_quality(&self) -> bool;
        fn export_quality(&self) -> u8;
        fn export_quality_enabled(&self) -> bool;
        fn export_has_lossless(&self) -> bool;
        fn export_lossless(&self) -> bool;
        fn export_png_compression(&self) -> u8;
        fn export_size(&self) -> u32;
        fn export_size_count(&self) -> usize;
        fn export_size_code_at(&self, index: usize) -> u32;
        fn export_size_label_at(&self, index: usize) -> String;
        fn export_size_enabled_at(&self, index: usize) -> bool;
        fn export_strip_metadata(&self) -> bool;
        fn export_note_count(&self) -> usize;
        fn export_note_at(&self, index: usize) -> String;
        fn export_set_format(&mut self, code: u8);
        fn export_set_quality(&mut self, quality: u8);
        fn export_set_lossless(&mut self, on: bool);
        fn export_set_png_compression(&mut self, code: u8);
        fn export_set_size(&mut self, code: u32);
        fn export_set_strip_metadata(&mut self, strip: bool);
        fn export_choose_custom_size(&mut self);
        fn export_size_custom_by(&self) -> u8;
        fn export_size_custom_value(&self) -> u32;
        fn export_set_size_by(&mut self, by: u8);
        fn export_set_custom_size(&mut self, by: u8, value: u32) -> bool;
        fn export_custom_size_readout(&self, by: u8, text: String) -> String;
        fn export_preview_covering(&self) -> bool;
        fn export_file_size(&self) -> String;
        fn export_preview_can_flick(&self) -> bool;
        fn export_preview_side(&self) -> u8;
        fn export_set_preview_side(&mut self, side: u8);
        fn export_keep(&self, kind: u8) -> bool;
        fn export_set_keep(&mut self, kind: u8, on: bool);
        fn export_keep_available(&self, kind: u8) -> bool;
        fn export_preview_resized(&self) -> bool;
        fn export_preview_own_size(&self) -> bool;
        fn export_set_preview_own_size(&mut self, on: bool);
        fn export_close(&mut self);
        fn export_commit(&mut self);
        fn info_line_visible(&self) -> bool;
        fn date_passing(&self) -> String;
        fn date_passing_style(&self) -> u8;
        fn info_line_text(&self) -> String;
        fn info_line_codec(&self) -> String;
        fn current_decode_error(&self) -> String;
        fn current_nothing_to_show(&self) -> bool;
        fn current_failure_title(&self) -> String;
        fn photo_library_presented(&self) -> bool;
        fn current_file_name(&self) -> String;
        fn info_line_is_live(&self) -> bool;
        fn info_line_is_shared(&self) -> bool;
        fn info_line_is_animated(&self) -> bool;
        fn info_line_is_video(&self) -> bool;
        fn info_line_is_audio(&self) -> bool;
        fn audio_extensions(&self) -> String;
        fn text_extensions(&self) -> String;
        fn song_card(&self) -> Vec<String>;
        fn module_notes(&self) -> ModuleNotesFfi;
        // -1 before the pattern's beginning and after its end.
        fn module_row_numbers(&self) -> Vec<i32>;
        fn module_row_text(&self) -> Vec<String>;
        fn module_channels(&self) -> Vec<u32>;
        fn module_levels(&self) -> Vec<f32>;
        // Under the title: what it is, and the name of the file.
        fn module_card_lines(&self) -> Vec<String>;
        fn song_length(&mut self, session: u64, seconds: f64);
        fn song_ended_early(&mut self, session: u64);
        fn song_showing(&self) -> bool;
        fn song_card_height(&self) -> f32;
        fn song_card_bottom(&self) -> f32;
        fn waveform_frame(&self) -> WaveformFrameFfi;
        // The strip: what's drawn once and then only moved. In points from its left edge.
        fn waveform_marks(&self) -> Vec<f32>;
        fn waveform_times(&self) -> Vec<String>;
        fn waveform_time_places(&self) -> Vec<f32>;
        fn waveform_width(&self) -> f32;
        fn waveform_view(&self) -> WaveformViewFfi;
        // The text view (task #173). `text_take` keeps what's to be drawn until the next one, for the calls that ask for its lines.
        fn text_presented(&self) -> bool;
        fn sums_up_a_text(&self) -> bool;
        fn text_seq(&self) -> u64;
        fn text_number(&self) -> u64;
        fn text_resize(&mut self, lines: f32, columns: u32);
        fn text_take(&mut self) -> TextPageFfi;
        fn text_line(&self, line: usize) -> TextLineFfi;
        fn text_line_string(&self, line: usize) -> String;
        // From, to, and 0 for a sign that can't be seen or 1 for broken bytes, again and again.
        fn text_aloud(&self) -> TextAloudFfi;
        fn text_line_marks(&self, line: usize) -> Vec<u32>;
        // From, to, 0xRRGGBBAA, and 1 for bold, 2 for italic and 4 for underlined, again and again.
        fn text_line_spans(&self, line: usize) -> Vec<u32>;
        // From and to, again and again: what somebody looks for.
        fn text_line_found(&self, line: usize) -> Vec<u32>;
        fn text_find(&mut self, what: &str);
        fn text_find_next(&mut self, back: bool);
        fn text_find_how(&self) -> u8;
        fn set_text_find_how(&mut self, how: u8, what: &str);
        fn text_find_wrong(&self, what: &str) -> String;
        fn text_finds_in_a_part(&self) -> bool;
        fn text_places(&self, text: &str, what: &str, most: usize) -> Vec<u32>;
        fn text_search(&self) -> TextSearchFfi;
        // The menus: what the text on the screen does, and its encodings. Number 0 is Automatic.
        // A page that was made from the file, such as Markdown's. 0: there's none on the screen.
        fn text_page_number(&self) -> u64;
        fn text_page_key(&self) -> String;
        fn text_page_json(&self) -> String;
        // What the keys want, two numbers for each: 0 lines, 1 pages, 2 the top, 3 the end, 4 select all, 5 copy.
        fn text_page_moves(&mut self) -> Vec<i32>;
        // An arrow key is down, or its way isn't done: how many lines down the page goes for its next picture.
        fn page_glides(&self) -> bool;
        fn page_glide(&mut self) -> f32;
        fn text_page_selected(&mut self, something: bool);
        // Where the host goes: "#heading", an address, or "" for nowhere.
        fn text_follow_link(&mut self, link: &str) -> String;
        fn text_page_picture(&self, link: &str) -> String;
        fn book_has_picture(&mut self, link: &str) -> u8;
        fn book_picture(&mut self, link: &str) -> Vec<u8>;
        fn book_turn(&mut self, on: bool) -> bool;
        // The pieces of the line at the end of a book's page: what a part is called, and a click on it. Counted from 0.
        fn book_part_says(&self, part: u32) -> String;
        fn book_go_to(&mut self, part: u32);
        // Its contents in the left pane. 0: they aren't on the screen. Another number: ask for them again, as JSON.
        fn book_has_contents(&self) -> bool;
        fn book_contents_seq(&self) -> u64;
        fn book_contents(&self) -> String;
        fn book_contents_go(&mut self, line: u32);
        fn book_contents_fold(&mut self, line: u32);
        fn toggle_book_contents(&mut self);
        // The book's page is a photo, and these are the arrows and the line below it, as JSON. "": it isn't.
        fn book_photo_ways(&self) -> String;
        fn page_begins(&self) -> i64;
        fn text_page_folder(&self) -> String;
        // 0: the file only has its source, which is on the screen, 1, or not, 2.
        fn text_shows_source(&self) -> u8;
        // The sides that the file has, for the switch. 0: only one. Otherwise 1 for a preview, 2 for a formatted text, 4 if the preview is a
        // picture, and 16, 32 or 48 for the one on the screen: the preview, the formatted text or the source.
        fn text_sides(&self) -> u8;
        // 1, 2 or 3, in the same order.
        fn text_show_side(&mut self, side: u8);
        fn text_wraps(&self) -> bool;
        fn text_has_numbers(&self) -> bool;
        fn toggle_text_wrap(&mut self);
        fn toggle_text_numbers(&mut self);
        fn text_encoding_name(&self, number: u32) -> String;
        fn text_encoding_chosen(&self) -> u32;
        fn choose_text_encoding(&mut self, number: u32);
        // "": it's nothing for a browser.
        fn text_for_a_browser(&self) -> String;
        fn text_font(&self) -> String;
        // A title and a line more, or nothing.
        fn text_trouble(&self) -> Vec<String>;
        fn text_scroll(&mut self, lines: f32) -> f32;
        fn text_scroll_to(&mut self, part: f64);
        fn text_press(&mut self, line: usize, at: usize, clicks: u32, extend: bool);
        fn text_drag(&mut self, line: usize, at: usize);
        fn text_has_selection(&self) -> bool;
        fn text_settings(&self) -> TextSettingsFfi;
        fn set_text_settings(&mut self, font: &str, chosen: TextSettingsFfi);
        fn waveform_back(&self) -> String;
        fn waveform_go_back(&mut self);
        fn waveform_zoom(&mut self, closer: bool);
        // "3 of 9" and the title of the chapter or track that's playing, or nothing.
        fn playing_title(&self) -> Vec<String>;
        // Another number whenever the strip is another one. 0 for none.
        fn waveform_key(&self) -> u64;
        fn waveform_picture(
            &self,
            rows: usize,
            played: bool,
            color: u32,
            peaks: f32,
            levels: f32,
            dark: bool,
        ) -> Vec<u8>;
        // Another number whenever the picture is another one, and 0 for a waveform.
        fn spectrogram_key(&self) -> u64;
        // Red, green, blue and alpha, `spectrogram_rows` of them from the top.
        fn spectrogram_pixels(&self) -> Vec<u8>;
        fn spectrogram_rows(&self) -> usize;
        fn set_video_controls_held(&mut self, held: bool);
        fn take_pending_video_bytes(&mut self) -> VideoBytes;
        fn take_pending_poster_bytes(&mut self, request_id: u64) -> VideoBytes;
        fn video_poster_ready(
            &mut self,
            request_id: u64,
            item: u64,
            w: u32,
            h: u32,
            data_ptr: usize,
            len: usize,
        );
        fn library_frame_ready(
            &mut self,
            request_id: u64,
            w: u32,
            h: u32,
            data_ptr: usize,
            len: usize,
        );
        fn deck_of_details(&self) -> u64;
        fn archive_video_meta_ready(
            &mut self,
            deck: u64,
            item: u64,
            codec: String,
            fps_milli: u32,
            duration_ms: i64,
            has_audio: bool,
        );
        fn video_placement(&self) -> VideoPlacementFfi;

        // Subtitles (task #90): a premultiplied RGBA8 overlay + where it goes. Pulled on
        // a generation change only, like the thumbnail pixels.
        fn draws_subtitles(&self) -> bool;
        fn subtitle_gen(&self) -> u64;
        fn subtitle_width(&self) -> u32;
        fn subtitle_height(&self) -> u32;
        fn subtitle_rgba(&self) -> Vec<u8>;
        fn subtitle_rect(&self) -> VideoPlacementFfi;
        fn info_line_align(&self) -> u8;
        fn play_hint_kind(&self) -> u8;
        fn play_hint_seq(&self) -> u64;
        // The archive door card (task #105) + its artwork. The card is a per-pump snapshot;
        // the artwork is a static asset the host pulls exactly once and caches.
        fn door_card(&self) -> DoorCardFfi;
        fn door_contents(&self) -> Vec<String>;
        fn door_locked(&self) -> bool;
        fn ansi_art_look(&self) -> u8;
        fn set_ansi_art_look(&mut self, look: u8);
        fn door_diz_width(&self) -> u32;
        fn door_diz_height(&self) -> u32;
        fn door_diz_rgba(&self) -> Vec<u8>;
        fn door_diz_text(&self) -> String;
        fn diz_sample_width(tall: bool) -> u32;
        fn diz_sample_height(tall: bool) -> u32;
        fn diz_sample_rgba(tall: bool) -> Vec<u8>;
        fn diz_sample_text(tall: bool) -> String;
        fn door_art_width() -> u32;
        fn door_art_height() -> u32;
        fn door_art_rgba() -> Vec<u8>;
        fn fire_art_width() -> u32;
        fn fire_art_height() -> u32;
        fn fire_art_rgba() -> Vec<u8>;
        fn padlock_art_width() -> u32;
        fn padlock_art_height() -> u32;
        fn padlock_art_rgba() -> Vec<u8>;
        fn pdf_page_art_width() -> u32;
        fn pdf_page_art_height() -> u32;
        fn pdf_page_art_rgba() -> Vec<u8>;
        fn files_may_be_moved_away(files: Vec<String>) -> bool;
        fn describe_instruction(max_tokens: u32) -> String;
        fn settings_form(&self) -> SettingsFormFfi;
        fn settings_edited(&mut self, form: SettingsFormFfi);

        // The Quick Sort settings tab (task #136). Indexed accessors rather than a
        // `Vec<QuickSortSlotFfi>`, for the same reason the keymap editor and the subtitle
        // font list are indexed: a Vec of structs carrying Strings does not cross back to
        // Swift. Sixteen slots × three reads on open is nothing.
        fn quick_sort_slot_count() -> usize;
        fn quick_sort_slot_folder(&self, i: usize) -> String;
        fn quick_sort_slot_label(&self, i: usize) -> String;
        fn quick_sort_slot_mode(&self, i: usize) -> u8;
        fn sort_selected_title(&self, button: bool) -> String;
        // The chord currently bound to this slot, formatted for display ("1", "⇧ 2"), or ""
        // when unbound. Read from the LIVE keymap, not the defaults table, so a slot the user
        // rebound in Shortcuts shows what it actually answers to.
        fn quick_sort_slot_chord(&self, i: usize) -> String;
        fn quick_sort_set_slot(&mut self, i: usize, folder: String, label: String, mode: u8);
        // Settings ▸ Quick Sort ▸ Clear All — the feature's privacy escape hatch. One call
        // rather than sixteen `set_slot("")`s so it is a single deliberate action, and so a
        // partial failure can't leave half the folder names on disk.
        fn quick_sort_clear_all(&mut self);

        // Subtitle controls in Video settings (task #90.4). Its own pull/push pair, separate from
        // the 37-field settings form — see SubtitleStyleFfi.
        fn subtitle_style_form(&self) -> SubtitleStyleFfi;
        fn subtitle_style_edited(&mut self, form: SubtitleStyleFfi);
        // Behaviour, not style — deliberately NOT on SubtitleStyleFfi, which drives the
        // preview swatch (task #99).
        fn forced_subtitles(&self) -> bool;
        fn set_forced_subtitles(&mut self, on: bool);
        fn automatic_transcription(&self) -> bool;
        fn transcription_offered(&self) -> bool;
        fn set_automatic_transcription(&mut self, on: bool);
        // The curated font list the picker shows. Indexed accessors, not a Vec<String>:
        // that does not cross back to Swift (same reason the keymap editor is indexed).
        fn subtitle_font_count() -> usize;
        fn subtitle_font_name(i: usize) -> String;
        // The slider bounds, from the SAME constants `SubtitleStyle::clamped` uses — so a
        // control can never offer a value the clamp quietly takes back. A slider that
        // snaps when you let go is worse than one that never went there.
        fn subtitle_max_size_pct() -> f32;
        fn subtitle_min_picture_scale() -> f32;
        fn subtitle_max_picture_scale() -> f32;
        fn subtitle_max_shadow_blur_px() -> f32;
        fn subtitle_max_shadow_offset_px() -> f32;
        fn subtitle_max_line_spacing() -> f32;
        // The shipped defaults, for the pane's Restore Defaults button.
        //
        // ⚠ A free function, NOT a Swift-side copy of the numbers. The draft used to
        // hard-code them, which meant Restore Defaults and a fresh config could hand back
        // different looks the moment either side was tuned — and tuning is the whole point
        // of this pane. One source, so they cannot drift.
        fn subtitle_style_defaults() -> SubtitleStyleFfi;
        // The live preview swatch: RGBA8, w*h, top-left origin. Takes the DRAFT style so
        // it tracks a slider drag with no save round-trip. Drawn with the SAME rasterizer,
        // to_params, and place() the real overlay uses, so it cannot drift from what a
        // film actually shows. Costs one shape+raster (~0.15 ms) plus the backdrop fill.
        fn subtitle_preview_rgba(&mut self, form: SubtitleStyleFfi, w: u32, h: u32) -> Vec<u8>;
        // Whether the preview can draw yet. FontSystem::new() is 261 ms, so it is built on
        // a worker; until it lands the preview would be a blank frame. The pane shows a
        // placeholder rather than a lie.
        fn subtitle_preview_ready(&mut self) -> bool;

        // The AI tab's Test-connection probe (task #44). A free function — stateless (just
        // an HTTP GET /models), so it's safe to call from a Swift background task without
        // touching the core. Blocking; the caller runs it off the main thread.
        fn probe_describe_endpoint(url: String) -> ProbeResultFfi;

        // The CLI (task #78). cli_preflight runs FIRST (free fn — no engine for --help);
        // apply_launch_args re-parses on the built handle (overrides + path stash);
        // open_launch_paths consumes the stash once the canvas exists (consumed-once).
        fn cli_preflight(
            argv: Vec<String>,
            version: String,
            stdout_tty: bool,
            stderr_tty: bool,
        ) -> LaunchPreflightFfi;
        fn apply_launch_args(&mut self, argv: Vec<String>, version: String);
        fn open_launch_paths(&mut self) -> bool;
        // The never-consumed launch-path record — the host's Apple-Event echo filter
        // (a bare-path launch delivers the same path via argv AND a document-open).
        fn launch_path_count(&self) -> usize;
        fn launch_path_at(&self, i: usize) -> String;
        // The --metrics end-of-run summary ("" when off) — printed by the host on quit.
        fn metrics_report(&self) -> String;
        // Closing by a route the core doesn't see: false = wait for poll_exit, then ask again.
        fn prepare_to_quit(&mut self) -> bool;
        fn may_look_for_updates(&mut self, may: bool);
        fn poll_exit(&mut self) -> u8;
        fn wants_display_awake(&self) -> bool;

        // The Shortcuts editor (NS2.6): a Rust-side draft keymap; rows by (group, index),
        // edits by stable action id; chords display as macOS glyphs.
        fn keymap_begin_edit(&mut self);
        fn keymap_group_count(&self) -> usize;
        fn keymap_group_title(&self, group: usize) -> String;
        fn keymap_group_len(&self, group: usize) -> usize;
        fn keymap_action_id(&self, group: usize, index: usize) -> String;
        fn keymap_action_label(&self, group: usize, index: usize) -> String;
        fn keymap_slot_display(&self, action_id: &str, slot: usize) -> String;
        fn menu_hint_display(&self, action_id: &str, space_toggles_video: bool) -> String;
        fn keymap_menu_chord(&self, action_id: &str) -> String;
        fn keymap_capture(
            &mut self,
            action_id: &str,
            slot: usize,
            key: &str,
            ctrl: bool,
            shift: bool,
            alt: bool,
            logo: bool,
        ) -> bool;
        fn keymap_last_note(&self) -> String;
        fn keymap_clear_slot(&mut self, action_id: &str, slot: usize);
        fn keymap_reset_defaults(&mut self);
        fn keymap_is_dirty(&self) -> bool;
        fn keymap_commit(&mut self);

        // Startup window state + geometry persistence (finalize item 2).
        fn startup_fullscreen(&mut self) -> bool;
        // The live appearance (saved preference, or the --theme launch override):
        // 0 system / 1 light / 2 dark — what applyAppearancePreference wears.
        fn effective_appearance(&self) -> u8;
        fn saved_geometry(&self) -> WindowGeometryFfi;
        fn note_window_geometry(&mut self, x: i32, y: i32, w: u32, h: u32);

        // The canvas surface (NS1 item 2). `layer_ptr` = the retained CAMetalLayer's
        // pointer bits (swift-bridge has no raw-pointer type; usize crosses as UInt).
        fn attach_layer(&mut self, layer_ptr: usize, width: u32, height: u32, scale: f32);
        fn detach_layer(&mut self);
        fn resized(&mut self, width: u32, height: u32, scale: f32);
        fn render(&mut self);
        fn wants_edr(&self) -> bool;
        fn set_edr_headroom(&mut self, headroom: f32);
        fn set_reduce_motion(&mut self, reduce: bool);
    }
}

/// Whether this is the program that runs `swift test`. A core in there is as real as the app's, so it would read and write
/// the settings of whoever runs the tests, and one of them left its folder in there (2026-12-29).
fn in_a_swift_test() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.file_name().is_some_and(|name| name == "xctest"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// The FFI constructor with test hygiene applied: `AppCoreHandle::new` builds a real
    /// host (`persist_prefs = true`), so a test that opens a deck would write the
    /// developer's actual settings.toml (`last_folder`). Every test constructs through
    /// here instead.
    pub(crate) fn test_handle(width: u32, height: u32, scale: f32) -> AppCoreHandle {
        let mut h = AppCoreHandle::new(width, height, scale);
        h.core.persist_prefs = false;
        // Whoever runs this has settings of their own, and these tests aren't about those. Nor about how they left Browse.
        h.core.settings = blaze_app_core::settings::Settings::default();
        h.core.browse = Default::default();
        h
    }

    /// Pull the queue dry, as the Swift host's drain loop does.
    fn drain(h: &mut AppCoreHandle) -> Vec<ffi::CoreEffectFfi> {
        std::iter::from_fn(|| h.next_effect()).collect()
    }

    /// Arm a synthetic in-flight folder scan **on the core** (task #126 step 1 moved the
    /// handle there), returning its progress handle and a live sender kept by the caller.
    /// Nothing has to actually walk a directory for the supersession contract to hold — but
    /// the sender stays alive so the fixture models a worker that is still RUNNING, not one
    /// that already hung up. Otherwise a dropped-but-never-cancelled handle would pass the
    /// test while a real walk kept going.
    fn arm_fake_dir_scan(
        h: &mut AppCoreHandle,
    ) -> (
        blaze_app_core::scan::ScanProgress,
        std::sync::mpsc::Sender<(u64, blaze_app_core::scan::ScanUpdate)>,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        let progress = blaze_app_core::scan::ScanProgress::new();
        h.core
            .arm_dir_scan(1, rx, progress.clone(), "fixture".into());
        (progress, tx)
    }

    /// #109 item 1 (winit parity, `8293a662`): starting an archive open must drop the
    /// in-flight folder scan. Left alive, the scan's next batch reaches the core and
    /// bootstraps/extends over the archive deck while the rings still hold the archive's
    /// textures — the "title advances, view frozen, door card over a photo" corruption.
    /// Asserted on the `.zip` SYNCHRONOUS path deliberately: it returns early, so it is the
    /// arm that would silently skip a cancel placed too late in the function.
    #[test]
    fn beginning_an_archive_open_supersedes_an_in_flight_folder_scan() {
        let mut h = test_handle(1920, 1080, 2.0);
        let (progress, _tx) = arm_fake_dir_scan(&mut h);
        h.core.scanning = true;

        // A path that does not exist: `scan::open_archive` fails, which is fine — the
        // supersession happens before the open is even attempted.
        h.begin_archive_open(
            std::env::temp_dir().join("blaze_ffi_no_such_archive.zip"),
            None,
        );

        assert!(
            h.core.dir_scan.is_none(),
            "the folder-scan worker must be dropped by a superseding archive open"
        );
        assert!(
            progress.is_cancelled(),
            "and told to stop — merely forgetting the handle leaves a real walk streaming \
             batches at the core until its next send"
        );
        assert!(
            !h.core.scanning,
            "and the core must stop believing a scan is running"
        );
    }

    /// The symmetric half: starting a folder scan drops an in-flight archive open, or a
    /// stale `ArchiveResolved` landing afterwards rebuilds the deck back onto the archive
    /// on top of the folder we are now scanning. `OpenProgress::is_cancelled` lets this
    /// half assert the worker was actually told to stop, not merely forgotten.
    #[test]
    fn beginning_a_folder_scan_supersedes_an_in_flight_archive_open() {
        let mut h = test_handle(1920, 1080, 2.0);
        let progress = blaze_source::OpenProgress::new();
        let (_tx, rx) = std::sync::mpsc::channel();
        h.core.arm_archive_open(
            1,
            rx,
            progress.clone(),
            std::env::temp_dir().join("blaze_ffi_superseded.7z"),
            None,
        );

        let dir = std::env::temp_dir().join("blaze_ffi_scan_supersedes");
        std::fs::create_dir_all(&dir).unwrap();
        h.begin_dir_scan(
            Source::Scan {
                roots: vec![dir],
                recursive: false,
            },
            Cursor::First,
            true,
        );

        assert!(
            h.core.archive_load.is_none(),
            "the archive-open worker must be dropped by a superseding folder scan"
        );
        assert!(
            progress.is_cancelled(),
            "and told to stop — a forgotten worker keeps reading the archive"
        );
    }

    /// Task #322: the "Opening…" sheet of a slow archive stayed up when something else was opened from Finder.
    #[test]
    fn the_sheet_of_a_slow_archive_goes_when_something_else_opens() {
        let mut h = test_handle(1920, 1080, 2.0);
        let progress = blaze_source::OpenProgress::new();
        let (_tx, rx) = std::sync::mpsc::channel();
        let archive = std::env::temp_dir().join("blaze_ffi_slow.7z");
        h.core.arm_archive_open(1, rx, progress, archive, None);
        h.core.now += std::time::Duration::from_secs(2);
        h.poll_archive_load();
        let shown = |h: &mut AppCoreHandle| {
            let _ = drain(h);
            h.shown_dialog
        };
        assert_eq!(shown(&mut h), Some(contract::DialogKind::Loading));
        h.poll_archive_load();
        assert_eq!(shown(&mut h), Some(contract::DialogKind::Loading));
        h.open_paths(vec!["a.jpg".into(), "b.jpg".into()]);
        h.poll_archive_load();
        assert_eq!(shown(&mut h), None);
        // Another one has nothing to do with it.
        h.shown_dialog = Some(contract::DialogKind::Settings);
        h.poll_archive_load();
        assert_eq!(shown(&mut h), Some(contract::DialogKind::Settings));
    }

    #[test]
    fn documentation_menu_command_reaches_the_mac_host_with_no_file_open() {
        let mut h = test_handle(1920, 1080, 2.0);
        h.menu_action("documentation");
        assert!(
            matches!(drain(&mut h).as_slice(), [ffi::CoreEffectFfi::ShellFlowAction(id)] if id == "documentation")
        );
    }

    /// Slice-1 proof: an event driven in through the FFI produces effects the host can pull
    /// out — the full round-trip through the real `AppCore::handle`, and the queue is emptied
    /// by a drain. Escape resolves (default keymap) to `Action::Quit`, a HOST-side flow
    /// command — so the drain must contain `ShellFlowAction("quit")` (NOT `CoreEffect::Quit`;
    /// the host runs the quit teardown), even on a headless core with no photos.
    /// The clock only moves with an event, and the window sleeps in between. A photo someone clicked
    /// on after a while seemed to have been there for just as long: an empty card came up at once.
    #[test]
    fn a_click_on_a_thumbnail_moves_the_clock() {
        let mut h = test_handle(1920, 1080, 2.0);
        let before = h.core.now;
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.thumb_click(0);
        assert!(h.core.now > before);
        let before = h.core.now;
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.show_only_selected(true);
        assert!(h.core.now > before);
    }

    #[test]
    fn event_in_produces_effects_out() {
        let mut h = test_handle(1920, 1080, 2.0);
        h.key_down("Escape", false, false, false, false, false);
        let effects = drain(&mut h);
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, ffi::CoreEffectFfi::ShellFlowAction(id) if id == "quit")),
            "Escape should resolve to the host-side quit flow action"
        );
        assert!(
            drain(&mut h).is_empty(),
            "draining empties the effect queue"
        );
    }

    /// An unknown key name is ignored (no panic, no effects) — the host can be liberal in
    /// what it forwards.
    #[test]
    fn unknown_key_name_is_ignored() {
        let mut h = test_handle(800, 600, 1.0);
        h.key_down("NotAKey", false, false, false, false, false);
        assert!(drain(&mut h).is_empty());
    }

    /// The host consumes a key the core owns and passes on one it doesn't — the rule that
    /// lets ⌘↓ (Open) act without AppKit beeping at an unmatched key equivalent, while the
    /// menu's own ⌘O still reaches the menu.
    #[test]
    fn key_is_bound_answers_for_the_hosts_consume_decision() {
        let h = test_handle(1920, 1080, 2.0);
        // ⌘↓ / ⌥↓: the keymap's Open aliases — the core's, so the host eats them. The name
        // is `"Down"`, the string `KeyMap.blazeKeyName` hands over for keyCode 0x7D — this
        // query is only ever right if it speaks the host's vocabulary.
        assert!(h.key_is_bound("Down", false, false, false, true));
        assert!(h.key_is_bound("Down", false, false, true, false));
        // ⌘O is a *menu* accelerator, deliberately not in the keymap — the host must pass
        // it on, or Open File would stop working.
        assert!(!h.key_is_bound("O", false, false, false, true));
        // Bare P is bound (and consumed); an unknown key name never claims anything.
        assert!(h.key_is_bound("P", false, false, false, false));
        assert!(!h.key_is_bound("NotAKey", false, false, false, true));
    }

    /// On a French keyboard the key printed Q is where US has A (task #343). With ⌘ it's Q, so that ⌘Q
    /// reaches the menu and quits. Before, it was ⌘A and selected every photo.
    #[test]
    fn with_command_a_key_counts_as_the_letter_on_it() {
        let mut h = test_handle(1920, 1080, 2.0);
        assert_eq!(h.key_pressed("A", "q", true, false), "Q");
        assert!(
            !h.key_is_bound("Q", false, false, false, true),
            "⌘Q is the menu's"
        );
        assert!(
            h.key_is_bound("A", false, false, false, true),
            "and ⌘A is the keymap's"
        );
        assert_eq!(h.key_released("A"), "Q");
        // Without ⌘ or ⌃ it's the same key (task #353): Q is the key that says Q on every keyboard.
        assert_eq!(h.key_pressed("A", "q", false, false), "Q");
        assert_eq!(h.key_released("A"), "Q");
        // The digits keep their place whatever they print, and a dead key prints nothing.
        assert_eq!(h.key_pressed("6", "§", true, false), "6");
        assert_eq!(h.key_pressed("[", "", true, false), "[");
        // The French comma is right of N, where US has M. The answer is in the keymap's own
        // spelling, which `key_down` reads like the host's.
        assert_eq!(h.key_pressed("M", ",", true, false), ",");
        assert!(
            h.key_is_bound(",", true, false, false, false),
            "⌃, is Settings"
        );
        assert!(h.key_is_bound("Comma", true, false, false, false));
        // A key the host's table has and the keymap hasn't is passed back as it came.
        assert_eq!(h.key_pressed("NotAKey", "x", true, false), "NotAKey");
        assert_eq!(h.key_released("NotAKey"), "NotAKey");
    }

    /// ⌘ is let go before the key: its repeats and its release keep the name it was pressed with.
    /// And when the window loses the keyboard, the releases go elsewhere, so nothing is kept.
    #[test]
    fn a_held_key_keeps_its_name_until_it_is_let_go_or_the_focus_is_lost() {
        let mut h = test_handle(1920, 1080, 2.0);
        assert_eq!(h.key_pressed("A", "q", true, false), "Q");
        assert_eq!(h.key_pressed("A", "q", false, true), "Q");
        assert_eq!(h.key_released("A"), "Q");
        assert_eq!(h.key_pressed("A", "q", true, false), "Q");
        h.focus_lost();
        // What comes next is decided anew: the keyboard layout was changed meanwhile, and the key prints "a".
        assert_eq!(h.key_pressed("A", "a", false, true), "A");
        assert_eq!(h.key_released("A"), "A");
        // Without that, a held key keeps its name through a change of the layout as well.
        assert_eq!(h.key_pressed("A", "q", false, false), "Q");
        assert_eq!(h.key_pressed("A", "a", false, true), "Q");
        assert_eq!(h.key_released("A"), "Q");
    }

    /// The Shortcuts editor asks the same rule without holding anything, so what it records is
    /// what works.
    #[test]
    fn the_shortcuts_editor_names_a_key_by_the_same_rule() {
        assert_eq!(shortcut_key_name("A", "q", true), "Q");
        assert_eq!(shortcut_key_name("A", "q", false), "Q", "with ⌘ or without");
        assert_eq!(shortcut_key_name("W", "z", true), "Z");
        assert_eq!(shortcut_key_name("Slash", "=", true), "=");
        assert_eq!(shortcut_key_name("Down", "", true), "Down");
        assert_eq!(shortcut_key_name("NotAKey", "x", true), "NotAKey");
    }

    /// Someone has put Delete Selected on ⌘E, and types a size into Export.
    #[test]
    fn a_text_field_only_lets_exporting_through() {
        let mut h = test_handle(1920, 1080, 2.0);
        let e = |h: &AppCoreHandle, shift| h.key_passes_text("E", false, shift, false, true);
        assert!(e(&h, true), "⇧⌘E");
        assert!(!e(&h, false), "nothing is on it");
        let chord = Modifiers {
            logo: true,
            ..Default::default()
        };
        let chord = chord.chord_with(BlazeKey::from_name("E").unwrap());
        h.core.keymap.set_slot(Action::DeleteSelected, 0, chord);
        assert!(h.key_is_bound("E", false, false, false, true));
        assert!(!e(&h, false));
        assert!(h.key_passes_text("Return", false, false, false, true), "⌘↩");
        assert!(!h.key_passes_text("Return", false, false, false, false));
        assert!(
            h.key_passes_text("B", false, false, false, true),
            "⌘B: Browse"
        );
    }

    /// A door on a deck of two items, presented — the fixture the door-card tests share.
    /// `FsSource` types items off the path, so no archive has to exist on disk for the
    /// card to describe one, which is the whole point: naming a door costs no read.
    fn handle_on_a_door() -> AppCoreHandle {
        let mut h = test_handle(1920, 1080, 2.0);
        let dir = std::env::temp_dir().join("blaze_ffi_door_card");
        let src: std::sync::Arc<dyn blaze_source::ItemSource> =
            std::sync::Arc::new(blaze_source::FsSource::new(vec![
                dir.join("photo.jpg"),
                dir.join("wedding-photos.zip"),
            ]));
        h.core
            .rebuild_playlist(src, dir.clone(), Some(dir), false, 0);
        h.core.displayed_item = Some(1); // the door
                                         // …and *presented*: `door_card` gates on `door_presented()` (the #108 fix, cd07a388)
                                         // so a card can never flash over the previous photo still held by the renderer. A
                                         // fixture that only names the door leaves `presented_epoch: None`, which reads as
                                         // "not on screen yet" and hides the card — this line is what the real present path
                                         // stamps, not a test-only shortcut.
        h.core.presented_epoch = Some(h.core.epoch);
        h
    }

    /// The card the host draws over the letterbox (task #105): visible only on a door, and
    /// carrying everything the SwiftUI view needs — because a door's frame is a 1×1
    /// transparent sentinel, so if the card is wrong or missing, the screen is *blank*.
    #[test]
    fn the_door_card_crosses_with_its_name_format_and_live_shortcut() {
        let mut h = handle_on_a_door();

        let card = h.door_card();
        assert!(card.visible);
        assert_eq!(card.name, "wedding-photos.zip", "the name, not the path");
        assert_eq!(card.format, "ZIP Archive");
        assert!(
            !card.shortcut.is_empty(),
            "the live keymap's Open key — the view must never hard-code P"
        );

        // On a photo the card is absent, not merely empty: the host gates its whole
        // overlay on `visible`, and a card floating over a picture would be a bug.
        h.core.displayed_item = Some(0);
        let card = h.door_card();
        assert!(!card.visible);
        assert!(card.name.is_empty() && card.format.is_empty());
    }

    /// The row in Settings > Text crosses as a number, in the order of the list, and a number
    /// that's none of them is automatic. The decoder hears of it at once.
    #[test]
    fn ansi_arts_look_crosses_as_a_number() {
        use blaze_app_core::settings::AnsiArtLook;
        use blaze_decode::{SceneIce, SceneLook};
        // This thread's own: the process-wide look is every other test's too.
        let _look = blaze_decode::force_scene_look(SceneLook::AsFile, SceneIce::AsFile);
        let mut h = test_handle(800, 600, 1.0);
        assert_eq!(h.ansi_art_look(), 0);
        for (number, look, drawn) in [
            (1, AnsiArtLook::Dos, SceneLook::Dos),
            (2, AnsiArtLook::Square, SceneLook::Square),
            (0, AnsiArtLook::AsFile, SceneLook::AsFile),
        ] {
            h.set_ansi_art_look(number);
            assert_eq!(h.ansi_art_look(), number);
            assert_eq!(h.core.settings.ansi_art_look, look);
            assert_eq!(blaze_decode::scene_look().0, drawn);
        }
        h.set_ansi_art_look(2);
        h.set_ansi_art_look(9);
        assert_eq!(
            (h.ansi_art_look(), blaze_decode::scene_look().0),
            (0, SceneLook::AsFile)
        );
    }

    /// A ZIP with these files in it, stored as they are: enough of the format for a reader
    /// that checks each file's sum.
    fn stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let sum = |bytes: &[u8]| {
            let mut crc = !0u32;
            for byte in bytes {
                crc ^= u32::from(*byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xEDB8_8320 & (!(crc & 1)).wrapping_add(1));
                }
            }
            !crc
        };
        let (mut zip, mut directory) = (Vec::new(), Vec::new());
        for (name, bytes) in files {
            let (at, size) = (zip.len() as u32, bytes.len() as u32);
            // Version, flags, stored, time and date, then the sum, both sizes and the name's length.
            let mut about = vec![20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0];
            about.extend(sum(bytes).to_le_bytes());
            about.extend([size.to_le_bytes(), size.to_le_bytes()].concat());
            about.extend((name.len() as u16).to_le_bytes());
            about.extend([0, 0]);
            zip.extend(b"PK\x03\x04");
            zip.extend(&about);
            zip.extend(name.bytes().chain(bytes.iter().copied()));
            directory.extend(b"PK\x01\x02\x14\x00");
            directory.extend(&about);
            // No comment, the first disk, no attributes.
            directory.extend([0u8; 10]);
            directory.extend(at.to_le_bytes());
            directory.extend(name.bytes());
        }
        let (at, count) = (zip.len() as u32, files.len() as u16);
        let size = directory.len() as u32;
        zip.extend(directory);
        zip.extend(b"PK\x05\x06\x00\x00\x00\x00");
        zip.extend([count.to_le_bytes(), count.to_le_bytes()].concat());
        zip.extend([size.to_le_bytes(), at.to_le_bytes()].concat());
        zip.extend([0, 0]);
        zip
    }

    /// A ZIP's `FILE_ID.DIZ` crosses as a picture for its card (task #173). The card says a
    /// number for it every pump, which costs nothing, and the pixels are asked for once:
    /// the number stays the same for as long as it's the same picture. A ZIP without one,
    /// and a photo, have 0 and no pixels.
    #[test]
    fn a_zips_diz_crosses_once_for_its_card() {
        let dir = tempfile::tempdir().unwrap();
        let diz: &[u8] = b"Blaze Art Pack\r\ntwelve pieces";
        let pack = stored_zip(&[("piece.ans", b"art"), ("FILE_ID.DIZ", diz)]);
        std::fs::write(dir.path().join("pack.zip"), pack).unwrap();
        std::fs::write(dir.path().join("plain.zip"), stored_zip(&[("a.jpg", b"a")])).unwrap();
        let mut h = test_handle(1920, 1080, 2.0);
        let files = ["pack.zip", "plain.zip", "photo.jpg"].map(|name| dir.path().join(name));
        let src: std::sync::Arc<dyn blaze_source::ItemSource> =
            std::sync::Arc::new(blaze_source::FsSource::new(files.to_vec()));
        let root = dir.path().to_path_buf();
        h.core
            .rebuild_playlist(src, root.clone(), Some(root), false, 0);
        let show = |h: &mut AppCoreHandle, item: usize| {
            h.core.displayed_item = Some(item);
            h.core.presented_epoch = Some(h.core.epoch);
        };
        show(&mut h, 0);
        // At once: the card, and no picture yet.
        let card = h.door_card();
        assert!(card.visible && card.diz == 0);
        assert_eq!((h.door_diz_width(), h.door_diz_rgba().len()), (0, 0));
        // Once a worker has looked, it's there.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while h.door_card().diz == 0 {
            assert!(std::time::Instant::now() < end, "no DIZ came");
            h.core.look_into_the_archive_on_screen();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let id = h.door_card().diz;
        assert_eq!(
            h.door_card().diz,
            id,
            "the same number for the same picture"
        );
        let (width, height) = (h.door_diz_width(), h.door_diz_height());
        assert_eq!(
            (width, height),
            (14 * 8, 2 * 16),
            "14 letters wide, two rows"
        );
        assert_eq!(h.door_diz_rgba().len(), (width * height * 4) as usize);
        assert_eq!(h.door_diz_text(), "Blaze Art Pack\ntwelve pieces");
        // A ZIP without one, and a photo.
        show(&mut h, 1);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while h.door_contents().first().map(String::as_str) != Some("known") {
            assert!(std::time::Instant::now() < end, "nothing is known");
            h.core.look_into_the_archive_on_screen();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!((h.door_card().diz, h.door_diz_width()), (0, 0));
        assert!(h.door_diz_rgba().is_empty() && h.door_diz_text().is_empty());
        show(&mut h, 2);
        assert_eq!(h.door_card().diz, 0);
        // The samples for the card's pictures are drawn by the same code.
        assert_eq!(
            (diz_sample_width(false), diz_sample_height(false)),
            (44 * 8, 7 * 16)
        );
        assert_eq!(
            (diz_sample_width(true), diz_sample_height(true)),
            (44 * 8, 16 * 16)
        );
        assert_eq!(diz_sample_rgba(true).len(), 44 * 8 * 16 * 16 * 4);
        assert!(diz_sample_text(true).contains("I C E L A N D"));
    }

    #[test]
    fn pdf_help_follows_the_displayed_item_even_before_unlock() {
        let mut h = test_handle(800, 600, 1.0);
        assert_eq!(h.context_guide(), 0);
        h.core.source = std::sync::Arc::new(blaze_source::FsSource::new(vec![
            "locked.PDF".into(),
            "photo.jpg".into(),
        ]));
        h.core.displayed_item = Some(0);
        assert_eq!(h.context_guide(), 1);
        assert_eq!(
            documentation_links().pdf,
            "https://blazeviewer.app/docs/pdf/"
        );
        h.core.displayed_item = Some(1);
        assert_eq!(h.context_guide(), 0);
    }

    #[test]
    fn pdf_text_input_is_a_snapshot_and_only_for_rendered_documents() {
        let mut h = test_handle(800, 600, 1.0);
        assert!(h.pdf_text_input().is_none());
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../blaze-decode/tests/fixtures/pages.pdf");
        h.core.source = std::sync::Arc::new(blaze_source::FsSource::new(vec![path.clone()]));
        h.core.displayed_item = Some(0);
        assert!(h.pdf_text_input().is_none());
        let source = h.core.source.as_ref();
        let img = engine::decode_item(source, 0, None, false).unwrap();
        h.core.current = Some(engine::meta_for(source, 0, path.parent().unwrap(), &img));
        let mut snapshot = h.pdf_text_input().unwrap();
        assert!(h.pdf_page_key().valid);
        assert_eq!(h.pdf_page_key().page, 0);
        h.core.current = None;
        h.core.source = std::sync::Arc::new(blaze_source::FsSource::new(vec![]));
        assert!(!h.pdf_page_key().valid);
        assert_eq!(
            snapshot.pdf_bytes(),
            include_bytes!("../../blaze-decode/tests/fixtures/pages.pdf")
        );
    }

    /// Codex's finding: the panel comes up again a tick before the tree knows the folder that's on screen by now. The row
    /// of the one before was taken for its row, and the list never scrolled to the right one.
    #[test]
    fn the_row_of_the_folder_before_isnt_the_one_to_scroll_to() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap().join("top"); // the tree hides `.tmp…`
        let photos = ["a/1.jpg", "b/2.jpg"].map(|n| root.join(n));
        for photo in &photos {
            std::fs::create_dir_all(photo.parent().unwrap()).unwrap();
            let jpeg = "../blaze-app-core/tests/fixtures/orient6.jpg";
            let jpeg = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(jpeg);
            std::fs::copy(jpeg, photo).unwrap();
        }
        let mut h = test_handle(800, 600, 1.0);
        let source = std::sync::Arc::new(blaze_source::FsSource::new(photos.to_vec()));
        h.core
            .rebuild_playlist(source, root.clone(), Some(root), true, 0);
        h.core.folder_tree_open = true;
        // The photos are really decoded meanwhile, and the first one comes up by itself at some point.
        let until_there = |h: &mut AppCoreHandle, item: usize, name: &str| {
            let end = Instant::now() + std::time::Duration::from_secs(5);
            loop {
                h.core.displayed_item = Some(item);
                h.core.now = Instant::now();
                h.core.tick();
                h.tree_refresh();
                let at = h.tree_current_row();
                if at >= 0 && h.tree_row_name(at as usize) == name {
                    return at;
                }
                assert!(Instant::now() < end, "{at}");
            }
        };
        let first = until_there(&mut h, 0, "a");
        h.core.displayed_item = Some(1);
        assert!(h.tree_current_path().ends_with('b'));
        assert_eq!(h.tree_current_row(), -1, "nobody has marked it yet");
        assert_eq!(until_there(&mut h, 1, "b"), first + 1);
    }

    /// The breadcrumb FFI (task #129) queues the SAME recursive folder-scan the Folders tree
    /// does, and is a safe no-op on a non-fs deck. Async by design: `open_plan` pushes
    /// `BeginDirScan` (the walker runs only on drain), so we assert the *queued* scan of the
    /// clicked ancestor — not a synchronous deck/root change.
    #[test]
    fn open_tree_folder_queues_a_recursive_scan_and_no_ops_off_fs() {
        let mut h = test_handle(800, 600, 1.0);
        // A disk deck with a current folder `/A/B` → `tree_is_fs()` holds (native tree is on).
        let src: std::sync::Arc<dyn blaze_source::ItemSource> = std::sync::Arc::new(
            blaze_source::FsSource::new(vec![std::path::PathBuf::from("/A/B/one.jpg")]),
        );
        h.core.rebuild_playlist(
            src,
            std::path::PathBuf::from("/A/B"),
            Some(std::path::PathBuf::from("/A/B")),
            true,
            0,
        );
        h.core.displayed_item = Some(0);
        assert!(h.core.tree_is_fs(), "native tree + a disk current folder");

        h.core.effects.clear();
        h.open_tree_folder("/A");
        let source = h.core.effects.iter().find_map(|e| match e {
            contract::CoreEffect::BeginDirScan { source, .. } => Some(source.clone()),
            _ => None,
        });
        match source {
            Some(Source::Scan { roots, recursive }) => {
                assert_eq!(
                    roots,
                    vec![std::path::PathBuf::from("/A")],
                    "scans the clicked ancestor"
                );
                assert!(recursive, "a folder opens recursively (the launch policy)");
            }
            other => panic!("expected a recursive BeginDirScan of /A, got {other:?}"),
        }

        // A non-fs deck (no current folder) → the click is a safe no-op, nothing queued.
        let mut off = test_handle(800, 600, 1.0);
        off.core.displayed_item = None;
        assert!(!off.core.tree_is_fs());
        off.core.effects.clear();
        off.open_tree_folder("/A");
        assert!(
            !off.core
                .effects
                .iter()
                .any(|e| matches!(e, contract::CoreEffect::BeginDirScan { .. })),
            "no scan on a non-fs deck"
        );
    }

    /// The artwork the card and the strip's archive cells draw. It is the **only** thing
    /// on a door's screen with pixels in it, so "it decodes" is load-bearing — and it
    /// crosses as straight-alpha RGBA8, which is what tells the host to build its CGImage
    /// with `.last` rather than the subtitle overlay's `.premultipliedLast`.
    #[test]
    fn the_door_artwork_decodes_and_crosses_as_straight_alpha_rgba8() {
        let (w, h) = (door_art_width(), door_art_height());
        assert!(w > 0 && h > 0, "the asset decodes");
        let rgba = door_art_rgba();
        assert_eq!(
            rgba.len(),
            (w as usize) * (h as usize) * 4,
            "RGBA8, four bytes a pixel — the host builds a CGImage straight off this"
        );
        // Cropped to its content, so the card's padding means what it says: an edge that
        // is entirely transparent means the crop didn't run.
        assert!(
            rgba.chunks_exact(4).any(|px| px[3] > 0),
            "the artwork has ink in it"
        );
    }

    /// An archive cell in the Thumbnails strip draws the artwork instead of a thumbnail —
    /// it has none, and asking for one would mean decompressing an archive nobody opened.
    /// The strip has no more right to do that than the prefetch ring does.
    #[test]
    fn the_strip_types_a_door_without_reading_it() {
        let h = handle_on_a_door();
        assert!(h.thumb_archive(1), "the door");
        assert!(!h.thumb_archive(0), "the photo");
        assert_eq!(
            h.thumb_badge(1),
            0,
            "no badge on a door — the folder artwork already says what it is"
        );
    }

    /// The launch-preflight outcome mapping (task #78): help/version/usage-error/missing
    /// path each produce the right (proceed, stream, exit code) triple — and the argv[0]
    /// regression guard: clap consumes element 0 as the program name, so the first REAL
    /// flag must still be seen.
    #[test]
    fn cli_preflight_outcomes() {
        // Piped/redirected streams (both flags false) — the plain-text render.
        let pf = |args: &[&str]| {
            cli_preflight(
                args.iter().map(|s| s.to_string()).collect(),
                "9.9.9-test".to_string(),
                false,
                false,
            )
        };
        // argv[0] regression: --help is argv[1] and must parse as help, not the bin name.
        let help = pf(&["blazeviewer", "--help"]);
        assert!(!help.proceed);
        assert_eq!(help.exit_code, 0);
        assert!(!help.use_stderr, "help goes to stdout");
        assert!(help.text.contains("--slideshow"), "renders the real help");
        assert!(
            !help.text.contains('\u{1b}'),
            "no ANSI styling into a pipe/redirect"
        );

        // A terminal stdout gets the colored help (the styling Windows shows).
        let colored = cli_preflight(
            vec!["blazeviewer".into(), "--help".into()],
            "9.9.9-test".into(),
            true,
            false,
        );
        assert!(
            colored.text.contains('\u{1b}'),
            "TTY stdout renders ANSI-styled help"
        );

        let ver = pf(&["blazeviewer", "--version"]);
        assert!(!ver.proceed);
        assert_eq!(ver.exit_code, 0);
        assert!(
            ver.text.contains("9.9.9-test"),
            "--version prints the host-supplied bundle string"
        );
        assert!(
            ver.text.contains("Blaze Viewer"),
            "--version wears the product name (display_name), not the bin name"
        );

        let bad = pf(&["blazeviewer", "--nope"]);
        assert!(!bad.proceed);
        assert_eq!(bad.exit_code, 2);
        assert!(bad.use_stderr, "usage errors go to stderr");

        // Mixed strictness: a nonexistent path is a usage error with the winit shell's
        // exact message (argv[0] regression for positionals too — the path is argv[1]).
        let missing = pf(&["blazeviewer", "/definitely/not/here.jpg"]);
        assert!(!missing.proceed);
        assert_eq!(missing.exit_code, 2);
        assert!(missing.use_stderr);
        assert!(missing
            .text
            .contains("no such file or folder: /definitely/not/here.jpg"));

        // A clean flag-only launch proceeds with no text.
        let ok = pf(&["blazeviewer", "--shuffle", "--theme", "dark"]);
        assert!(ok.proceed);
        assert!(ok.text.is_empty());
        assert_eq!(ok.exit_code, 0);
    }

    /// `apply_launch_args` applies the session overrides to the core (theme folds into
    /// `effective_appearance`, --shuffle into the launch nav) and stashes the paths —
    /// including the hidden `--pb-open` back-compat alias.
    #[test]
    fn apply_launch_args_applies_overrides_and_stashes_paths() {
        let mut h = test_handle(800, 600, 1.0);
        // The handle loads the developer's real settings; snapshot to prove the override
        // never lands there (whatever the saved values are).
        let saved_appearance = h.core.settings.appearance_mode;
        let saved_mute = h.core.settings.mute_live_audio;
        let dir = std::env::temp_dir();
        h.apply_launch_args(
            vec![
                "blazeviewer".into(),
                "--theme".into(),
                "dark".into(),
                "--shuffle".into(),
                "--mute".into(),
                "--pb-open".into(),
                dir.to_string_lossy().into_owned(),
            ],
            "9.9.9-test".into(),
        );
        assert_eq!(
            h.core.effective_appearance(),
            blaze_app_core::settings::AppearanceMode::Dark,
            "--theme is a live override, not a settings write"
        );
        assert!(h.core.effective_mute(), "--mute folds into effective_mute");
        assert_eq!(h.core.last_nav, blaze_app_core::Nav::Random);
        assert_eq!(
            h.pending_launch_paths,
            vec![dir.to_string_lossy().into_owned()]
        );
        // And the no-trace guarantee: the raw settings were not mutated.
        assert_eq!(
            h.core.settings.appearance_mode, saved_appearance,
            "overrides never land in Settings"
        );
        assert_eq!(h.core.settings.mute_live_audio, saved_mute);
    }

    /// A `--windowed` / `--fullscreen` launch override wins over the saved startup mode
    /// (deterministic in both directions, whatever the developer's real settings say),
    /// and the `effective_appearance` accessor folds a `--theme` override in the
    /// settings-form encoding (0 system / 1 light / 2 dark).
    #[test]
    fn launch_overrides_fold_into_startup_reads() {
        let mut h = test_handle(800, 600, 1.0);
        h.apply_launch_args(
            vec![
                "blazeviewer".into(),
                "--fullscreen".into(),
                "--theme".into(),
                "dark".into(),
            ],
            "v".into(),
        );
        assert!(
            h.startup_fullscreen(),
            "--fullscreen wins over the saved mode"
        );
        assert!(!h.core.windowed, "the windowed mirror follows");
        assert_eq!(h.effective_appearance(), 2, "--theme dark reads as 2");

        let mut w = test_handle(800, 600, 1.0);
        w.apply_launch_args(
            vec![
                "blazeviewer".into(),
                "-w".into(),
                "--theme".into(),
                "light".into(),
            ],
            "v".into(),
        );
        assert!(
            !w.startup_fullscreen(),
            "--windowed wins over the saved mode"
        );
        assert!(w.core.windowed);
        assert_eq!(w.effective_appearance(), 1);

        // No override: the accessor mirrors the saved preference's encoding.
        let plain = test_handle(800, 600, 1.0);
        let saved = match plain.core.settings.appearance_mode {
            blaze_app_core::settings::AppearanceMode::System => 0,
            blaze_app_core::settings::AppearanceMode::Light => 1,
            blaze_app_core::settings::AppearanceMode::Dark => 2,
        };
        assert_eq!(plain.effective_appearance(), saved);
    }

    /// `open_launch_paths` consumes the stash exactly once — the idempotence guard the
    /// bare-path double-delivery arbitration leans on. (No drain: the BeginDirScan effect
    /// stays queued, so no walker thread is spawned in the test.)
    #[test]
    fn open_launch_paths_is_consumed_once() {
        let mut h = test_handle(800, 600, 1.0);
        let dir = std::env::temp_dir().to_string_lossy().into_owned();
        h.apply_launch_args(
            vec!["blazeviewer".into(), "--pb-open".into(), dir],
            "v".into(),
        );
        assert!(h.open_launch_paths(), "first call opens the stashed paths");
        assert!(!h.open_launch_paths(), "second call is a no-op");
        // With nothing stashed at all, it is also a no-op.
        let mut empty = test_handle(800, 600, 1.0);
        empty.apply_launch_args(vec!["blazeviewer".into()], "v".into());
        assert!(!empty.open_launch_paths());
    }

    /// NS1 item 3 end-to-end (no Swift, no GPU): `open_path` on a real folder → the core's
    /// `BeginDirScan` effect is intercepted by the drain → the worker thread streams the
    /// walk → `tick` polls the batches into `ScanBatch`/`ScanDone` → the playlist
    /// bootstraps on the fixture image. The whole open flow, driven exactly as the Swift
    /// host drives it (open_path + a tick/drain loop).
    #[test]
    fn open_path_scans_a_folder_and_bootstraps_the_playlist() {
        const FIXTURE: &[u8] = include_bytes!("../../blaze-app-core/tests/fixtures/orient6.jpg");
        let dir = std::env::temp_dir().join(format!("blaze-mac-ffi-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("one.jpg"), FIXTURE).unwrap();

        let mut h = test_handle(800, 600, 1.0);
        h.open_path(dir.to_str().unwrap());
        let _ = drain(&mut h); // executes the intercepted BeginDirScan (spawns the worker)
        assert!(
            h.core.dir_scan.is_some(),
            "the scan worker should be in flight"
        );

        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while h.core.playlist.current().is_none() && Instant::now() < deadline {
            h.tick(); // polls the worker + applies ScanBatch/ScanDone, like the host's pump
            let _ = drain(&mut h);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            h.core.playlist.current(),
            Some(0),
            "the scan should bootstrap the playlist on the fixture image"
        );
        assert_eq!(h.core.source.len(), 1);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// A Scanning dialog that revealed (slow walk, nothing on screen yet) must close the
    /// moment the first image lands — the sheet blocks every key on the Swift host, so
    /// leaving it up until `ScanDone` blocked browsing for the whole walk (the owner-
    /// reported "blocking wait spinner" regression). The chip takes over as progress.
    #[test]
    fn first_scan_batch_closes_a_revealed_scanning_dialog() {
        const FIXTURE: &[u8] = include_bytes!("../../blaze-app-core/tests/fixtures/orient6.jpg");
        let dir = std::env::temp_dir().join(format!("blaze-mac-ffi-reveal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("one.jpg"), FIXTURE).unwrap();

        let mut h = test_handle(800, 600, 1.0);
        h.open_path(dir.to_str().unwrap());
        let _ = drain(&mut h); // executes the intercepted BeginDirScan (spawns the worker)
                               // Pretend the walk outlasted the reveal delay before finding anything: the
                               // Scanning dialog is up, exactly as the host would show it.
        h.shown_dialog = Some(contract::DialogKind::Scanning);

        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let mut effects = Vec::new();
        while !h.core.scan_bootstrapped && Instant::now() < deadline {
            h.tick();
            effects.extend(drain(&mut h));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(h.core.scan_bootstrapped, "fixture image should bootstrap");
        assert!(
            has_close(&effects),
            "the first batch must emit CloseDialog for the revealed Scanning sheet"
        );
        assert_eq!(
            h.shown_dialog, None,
            "the Scanning dialog must be gone as soon as a photo is on screen"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    fn has_dialog(effects: &[ffi::CoreEffectFfi], kind: &str) -> bool {
        effects
            .iter()
            .any(|e| matches!(e, ffi::CoreEffectFfi::ShowDialog(k) if k == kind))
    }

    fn has_close(effects: &[ffi::CoreEffectFfi]) -> bool {
        effects
            .iter()
            .any(|e| matches!(e, ffi::CoreEffectFfi::CloseDialog))
    }

    /// Bootstrap a one-photo playlist in a temp dir (the open_path pattern), returning the
    /// handle + the photo's path.
    fn handle_with_photo(tag: &str) -> (AppCoreHandle, PathBuf) {
        const FIXTURE: &[u8] = include_bytes!("../../blaze-app-core/tests/fixtures/orient6.jpg");
        let dir = std::env::temp_dir().join(format!("blaze-mac-ffi-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("one.jpg");
        std::fs::write(&file, FIXTURE).unwrap();
        let mut h = test_handle(800, 600, 1.0);
        h.open_path(dir.to_str().unwrap());
        let _ = drain(&mut h);
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        // Wait for the photo to bootstrap AND its metadata to load. Decodes moved
        // off the event loop (#18.5), so `current` (the displayed photo's meta) now
        // populates asynchronously via a decode-outcome drain in `tick` — the same
        // precondition the real app has before "Copy Image Details" has dimensions.
        while (h.core.playlist.current().is_none() || h.core.current.is_none())
            && Instant::now() < deadline
        {
            h.tick();
            let _ = drain(&mut h);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(h.core.playlist.current(), Some(0), "fixture bootstraps");
        assert!(h.core.current.is_some(), "photo metadata loaded");
        (h, file)
    }

    /// NS2: DeletePermanent is intercepted Rust-side — it arms the pending item and opens
    /// the confirm dialog (question carries the file name); No keeps the file, Yes runs the
    /// permanent delete. The whole loop through `handle_dialog_resolved`, no Swift.
    #[test]
    fn startup_mode_and_geometry_notes_are_honored() {
        // ⚠ This test must never tick past the 500 ms debounce — the core's tick 4e
        // would flush settings.save() to the user's REAL settings.toml.
        let mut h = test_handle(800, 600, 1.0);

        // Remember + last-mode-fullscreen → start fullscreen; the core mirror flips
        // without a settings write.
        h.core.settings.fullscreen = true;
        h.core.settings.startup_mode = blaze_app_core::settings::StartupMode::Remember;
        assert!(h.startup_fullscreen());
        assert!(!h.core.windowed);

        // Fullscreen → geometry notes are ignored (the monitor isn't a user spot).
        // (new_host loaded the REAL settings.toml, which may carry a saved geometry —
        // clear it so the assertion tests the note, not the user's config.)
        h.core.settings.window = None;
        h.note_window_geometry(1, 2, 300, 200);
        assert!(h.core.settings.window.is_none());

        // Windowed → the note lands + arms the debounced save.
        h.core.windowed = true;
        h.note_window_geometry(10, 20, 800, 600);
        let g = h.core.settings.window.expect("geometry noted");
        assert_eq!((g.x, g.y, g.w, g.h), (10, 20, 800, 600));
        assert!(h.core.geometry_save_at.is_some(), "debounced save armed");
        let out = h.saved_geometry();
        assert!(out.present);
        assert_eq!((out.x, out.y, out.w, out.h), (10, 20, 800, 600));
    }

    /// Task #42's missing persistence: the F toggle is the explicit action that persists
    /// the remembered mode + windowed geometry (the winit shell's `apply_window_mode`
    /// twin). The drain arm must surface `SetWindowMode` to the host AND disarm the
    /// debounced geometry save (it persists now — on a live host; the write itself is
    /// gated off here by `persist_prefs = false`).
    #[test]
    fn fullscreen_toggle_surfaces_set_window_mode_and_disarms_the_debounce() {
        let mut h = test_handle(800, 600, 1.0);
        h.core.windowed = true;
        h.core.settings.window = None; // new_host loaded the REAL settings.toml
        h.note_window_geometry(10, 20, 800, 600);
        assert!(h.core.geometry_save_at.is_some(), "debounced save armed");

        h.menu_action("fullscreen");
        let effects = drain(&mut h);
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, ffi::CoreEffectFfi::SetWindowMode(true))),
            "the F toggle should surface SetWindowMode(fullscreen) to the host"
        );
        assert!(!h.core.windowed);
        assert!(h.core.settings.fullscreen, "the remembered last mode flips");
        assert!(
            h.core.geometry_save_at.is_none(),
            "the toggle owns the save — the debounce must not fire later"
        );
    }

    /// Owner report: the toolbar's "2.0s" stood still until the key came up.
    #[test]
    fn the_toolbar_counts_along_while_a_speed_key_is_held() {
        let mut h = test_handle(800, 600, 1.0);
        h.core.initial_delay = std::time::Duration::from_millis(100);
        h.core.slideshow.interval = std::time::Duration::from_secs(4);
        h.tick();
        drain(&mut h);
        let changed = |h: &mut _| {
            let effects = drain(h);
            let marker = |e: &_| matches!(e, ffi::CoreEffectFfi::MenuStateChanged);
            effects.iter().any(marker)
        };
        h.core.slideshow_adjust_press(
            blaze_app_core::BlazeKey::BracketLeft,
            Action::SlideshowFaster,
        );
        let mut shown = vec![h.slideshow_interval_display()];
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.tick();
            let now = h.slideshow_interval_display();
            let told = changed(&mut h);
            if shown.last() != Some(&now) {
                assert!(told, "{now} never got to the toolbar");
                shown.push(now);
            }
        }
        assert!(shown.len() > 3, "{shown:?}");
        h.core.held.clear();
        h.tick();
        changed(&mut h);
        h.tick();
        assert!(!changed(&mut h), "and quiet when nothing changes");
    }

    /// Owner report: "Save Rotation not implemented on the Mac version." Prove the FFI
    /// chain — rotate via the menu id, save via the menu id, and the JPEG's bytes on
    /// disk actually change (the pure core arm from NS0 5.6 writes the EXIF orientation).
    #[test]
    fn save_rotation_writes_the_exif_orientation() {
        let (mut h, file) = handle_with_photo("saverot");
        let before = std::fs::read(&file).unwrap();

        h.menu_action("rotate_cw");
        // The next tick must notice the unsaved rotation and re-mirror the menu state
        // (Save Rotation enables) — the missing half of the owner's report: the item sat
        // on MenuState::default() (disabled) because nothing ever emitted SetMenuState.
        h.tick();
        let effects = drain(&mut h);
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, ffi::CoreEffectFfi::MenuStateChanged)),
            "a rotation should re-mirror the menu state"
        );
        assert!(
            h.menu_state().save_rotation_enabled,
            "Save Rotation should enable once a rotation is pending"
        );

        h.menu_action("save_rotation");
        until(&mut h, |_, _| std::fs::read(&file).unwrap() != before);

        let after = std::fs::read(&file).unwrap();
        assert_ne!(
            before, after,
            "the JPEG on disk should carry the new orientation"
        );
        std::fs::remove_dir_all(file.parent().unwrap()).ok();
    }

    #[test]
    fn copy_image_details_lands_exif_text_on_the_clipboard_seam() {
        // Owner report "doesn't seem to be implemented" — prove the whole chain:
        // menu id → dispatch → core copy_image_details → WriteClipboard marker →
        // the pull accessor the Swift pasteboard writer uses.
        let (mut h, file) = handle_with_photo("copydetails");
        h.menu_action("copy_image_details");
        // A worker looks first whether it's still the same file (task #312), so it takes a tick or two.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let copied = loop {
            let marker = |e: &ffi::CoreEffectFfi| matches!(e, ffi::CoreEffectFfi::WriteClipboard);
            if drain(&mut h).iter().any(marker) {
                break true;
            }
            if std::time::Instant::now() > end {
                break false;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
            h.tick();
        };
        assert!(
            copied,
            "copy_image_details should emit the clipboard marker"
        );
        let text = h.take_clipboard_text();
        assert!(text.contains("one.jpg"), "filename line present: {text:?}");
        assert!(text.contains("Dimensions:"), "metadata present: {text:?}");
        std::fs::remove_dir_all(file.parent().unwrap()).ok();
    }

    /// Files are looked at and changed on a thread. As the app does, tick until it's there.
    fn until(h: &mut AppCoreHandle, so: impl Fn(&AppCoreHandle, &[ffi::CoreEffectFfi]) -> bool) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let effects = drain(h);
            if so(h, &effects) {
                return;
            }
            assert!(std::time::Instant::now() < end, "it never came");
            std::thread::sleep(std::time::Duration::from_millis(2));
            h.tick();
        }
    }

    /// #131 A.3 — the confirm now renders from the core's `ShowDeleteConfirm { name }` effect
    /// (the macOS `ShellFlowAction(DeletePermanent)` lever + shell `confirm_delete_permanent`
    /// were removed): `delete_permanent` → core `request_delete_confirm` → `ShowDeleteConfirm`
    /// → the `next_effect` render arm composes the question + surfaces `ShowDialog("confirm")`.
    /// Yes still routes back through `ConfirmAnswered(true)` → `do_delete(.., true)`.
    #[test]
    fn delete_permanent_confirms_then_deletes() {
        let (mut h, file) = handle_with_photo("delete");

        h.menu_action("delete_permanent");
        until(&mut h, |_, effects| has_dialog(effects, "confirm"));
        assert!(
            h.dialog_message().contains("one.jpg"),
            "the question names the file: {:?}",
            h.dialog_message()
        );
        // The `ShowDeleteConfirm` render arm must track the shown dialog + pause the slideshow.
        assert_eq!(h.shown_dialog, Some(contract::DialogKind::Confirm));
        assert!(h.core.dialog_open, "the confirm marks a dialog open");

        h.dialog_confirm_answered(false);
        let effects = drain(&mut h);
        assert!(has_close(&effects), "No closes the dialog");
        assert!(h.shown_dialog.is_none(), "No clears the shown dialog");
        assert!(!h.core.dialog_open, "No clears the dialog-open flag");
        assert!(file.exists(), "No leaves the file alone");

        h.menu_action("delete_permanent");
        until(&mut h, |_, effects| has_dialog(effects, "confirm"));
        h.dialog_confirm_answered(true);
        until(&mut h, |_, _| !file.exists());

        std::fs::remove_dir_all(file.parent().unwrap()).ok();
    }

    /// The proxy-icon source: a real on-disk photo reports its path; an empty deck (and an
    /// archive entry — no file) reports "".
    #[test]
    fn current_photo_path_names_the_displayed_file() {
        let h = test_handle(800, 600, 1.0);
        assert_eq!(h.current_photo_path(), "", "empty deck → no proxy icon");

        assert!(!h.current_photo_is_elsewhere());

        let (mut h, file) = handle_with_photo("proxy");
        assert_eq!(h.current_photo_path(), file.to_string_lossy());
        assert!(!h.current_photo_is_elsewhere(), "this Mac's own disk");
        // AppKit mustn't be sent to a share on the app's own thread.
        let there = PathBuf::from("/Volumes/Blaze Test Share/a.jpg");
        h.core.source = std::sync::Arc::new(blaze_source::FsSource::new(vec![there]));
        assert!(h.current_photo_is_elsewhere());
        std::fs::remove_dir_all(file.parent().unwrap()).ok();
    }

    /// REGRESSION (owner-found 2026-07-20): a wrong password on an archive that goes through
    /// the Loading sheet — .7z, tar, or any cached-password auto-try — showed NO error. The
    /// retry arrives while `shown_dialog` is `Loading`, and the old code required it to be
    /// `Password` before setting the message, so the user just saw the field clear itself with
    /// no explanation. Only the synchronous-ZIP path (which never shows Loading) ever worked.
    /// The winit shell had the identical bug.
    #[test]
    fn a_wrong_password_reports_the_error_even_after_the_loading_sheet() {
        let mut h = test_handle(800, 600, 1.0);
        // The state a .7z retry actually arrives in: the Loading sheet replaced the prompt.
        h.shown_dialog = Some(contract::DialogKind::Loading);

        h.apply_archive_outcome(blaze_app_core::archive_open::ArchiveOutcome::NeedPassword {
            path: PathBuf::from("/vault/locked.7z"),
            wrong: true,
        });

        assert!(
            !h.dialog_password_error().is_empty(),
            "a wrong password must say so, whichever sheet happened to be up"
        );
        let effects = drain(&mut h);
        assert!(has_dialog(&effects, "password"), "and re-prompt");
    }

    /// The other half: a FIRST prompt carries no error, so the message is not sticky.
    #[test]
    fn a_first_password_prompt_carries_no_error() {
        let mut h = test_handle(800, 600, 1.0);
        h.apply_archive_outcome(blaze_app_core::archive_open::ArchiveOutcome::NeedPassword {
            path: PathBuf::from("/vault/locked.7z"),
            wrong: false,
        });
        assert!(h.dialog_password_error().is_empty());
    }

    /// NS2: the password flow — PasswordRequired prompts (message names the archive), a
    /// wrong attempt re-prompts in place with the inline error, and a submitted entry
    /// drives Checking + the re-open (which fails here — the path doesn't exist — so the
    /// prompt closes and the error surfaces natively).
    #[test]
    fn password_required_prompts_and_a_submit_rechecks() {
        let mut h = test_handle(800, 600, 1.0);
        let path = PathBuf::from("/nonexistent/locked.7z");

        h.apply_archive_outcome(blaze_app_core::archive_open::ArchiveOutcome::NeedPassword {
            path: path.clone(),
            wrong: false,
        });
        h.core.password_archive = Some(path.clone()); // the core's transition sets this
        let effects = drain(&mut h);
        assert!(has_dialog(&effects, "password"));
        assert!(h.dialog_message().contains("locked.7z"));
        assert!(
            h.dialog_password_error().is_empty(),
            "fresh prompt, no error"
        );
        assert_eq!(h.core.password_archive.as_deref(), Some(path.as_path()));

        // A wrong attempt (a user-entered password) re-prompts with the inline error.
        h.apply_archive_outcome(blaze_app_core::archive_open::ArchiveOutcome::NeedPassword {
            path: path.clone(),
            wrong: true,
        });
        let effects = drain(&mut h);
        assert!(has_dialog(&effects, "password"));
        assert!(
            !h.dialog_password_error().is_empty(),
            "retry shows the error"
        );

        // Submit → Checking now, then BeginArchiveOpen (intercepted onto this crate's
        // worker during the drain — `next_effect` calls `begin_archive_open`).
        h.password_submitted("hunter2".to_string());
        let effects = drain(&mut h);
        assert!(effects
            .iter()
            .any(|e| matches!(e, ffi::CoreEffectFfi::SetDialogChecking)));

        // A 7z opens on a worker thread (`ArchiveKind::background_open`), so the failure —
        // the bogus path can't be opened — lands via `poll_archive_load` on a later tick,
        // not inline (this is why the old drain-only assertion broke once 7z went async in
        // #102). Pump `tick()` until the load clears; bounded so a genuine hang fails the
        // test instead of blocking CI. The worker errors on a missing file almost at once,
        // so this is one or two iterations in practice.
        let mut effects = Vec::new();
        let mut settled = false;
        for _ in 0..400 {
            if h.core.archive_load.is_none() {
                settled = true;
                break;
            }
            h.tick();
            effects.extend(drain(&mut h));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            settled,
            "the worker never reported — the archive load is stuck"
        );
        assert!(has_close(&effects));
        assert!(effects
            .iter()
            .any(|e| matches!(e, ffi::CoreEffectFfi::ReportError(_))));
        assert!(
            h.core.password_archive.is_none(),
            "failed open forgets the archive"
        );
    }

    /// NS2: Esc on a shown dialog routes through the core's Dismissed reaction — the
    /// dialog closes, the mirrors clear, and the esc-guard arms (so the Esc can't leak
    /// into quit).
    #[test]
    fn dismissing_the_shown_dialog_closes_and_guards() {
        let mut h = test_handle(800, 600, 1.0);
        h.shown_dialog = Some(contract::DialogKind::Scanning);
        h.core.dialog_open = true;

        h.dialog_dismissed();
        let effects = drain(&mut h);
        assert!(has_close(&effects));
        assert!(h.shown_dialog.is_none());
        assert!(!h.core.dialog_open);
        assert!(h.core.esc_guard_until.is_some(), "esc-guard armed");
    }

    /// NS2.6: the Shortcuts-editor draft — capture binds (with the steal note when the
    /// chord had another owner), clear unbinds, dirty tracks edits, and none of it
    /// touches the live keymap until `keymap_commit`. Pure draft ops — no keymap.toml
    /// I/O (the commit itself applies + persists REAL config, so it's never exercised
    /// here; only its clean no-op path is).
    #[test]
    fn keymap_draft_captures_steals_and_clears() {
        let mut h = test_handle(800, 600, 1.0);
        h.keymap_begin_edit();
        assert!(!h.keymap_is_dirty());
        assert!(h.keymap_group_count() > 0);
        assert_eq!(h.keymap_group_title(0), "Navigation");
        assert_eq!(h.keymap_action_id(0, 0), "next");

        // Hermetic: the draft opens as a clone of the LIVE keymap — on a dev machine
        // that's the real keymap.toml, which the auto-saving editor now rewrites
        // freely. Reset the draft to the built-in defaults so the steal/clear
        // assertions never depend on whatever the developer last bound in the app.
        h.keymap_reset_defaults();
        let next = Action::from_id("next").unwrap();
        let live_next_before = h.core.keymap.slot(next, 0);

        // Space is Next's default primary → binding it to Prev steals it (note names Next).
        assert!(h.keymap_capture("prev", 0, "Space", false, false, false, false));
        assert!(h.keymap_is_dirty());
        assert!(
            h.keymap_last_note().contains("Next"),
            "steal note names the prior owner: {:?}",
            h.keymap_last_note()
        );
        assert_eq!(h.keymap_slot_display("prev", 0), "Space");

        // Unknown key names are refused (host stays armed) and don't dirty further state.
        assert!(!h.keymap_capture("prev", 1, "NotAKey", false, false, false, false));

        h.keymap_clear_slot("prev", 0);
        assert_eq!(h.keymap_slot_display("prev", 0), "");

        // The LIVE keymap is untouched throughout (draft-only until commit).
        assert_eq!(h.core.keymap.slot(next, 0), live_next_before);

        // Reset restores defaults in the draft.
        h.keymap_reset_defaults();
        assert_eq!(h.keymap_slot_display("next", 0), "Space");
        assert!(h.keymap_is_dirty());
    }

    /// Auto-save guards: an unchanged Settings form and a clean Shortcuts draft are hard
    /// no-ops — no `SettingsEdited` event, no effects, nothing applied. This is what keeps
    /// the window's initial `onChange` echo and the close-time flush from touching disk.
    /// (The *changed* path applies + persists the REAL settings.toml/keymap.toml, so it's
    /// deliberately not exercised end-to-end; the fold itself is covered below.)
    #[test]
    fn unchanged_settings_and_clean_keymap_commit_are_noops() {
        let mut h = test_handle(800, 600, 1.0);
        // Pin known-good settings so the form→fold round-trip is exact regardless of
        // whatever the dev machine's real settings.toml contains.
        h.core.settings = blaze_app_core::settings::Settings::default();
        let before = h.core.settings.clone();

        h.settings_edited(h.settings_form());
        assert_eq!(h.core.settings, before, "unchanged form applies nothing");
        assert!(drain(&mut h).is_empty(), "unchanged form emits no effects");

        h.keymap_begin_edit();
        h.keymap_commit(); // not dirty → no-op
        assert!(
            drain(&mut h).is_empty(),
            "clean draft commit emits no effects"
        );
        assert!(
            h.keymap_draft.is_some(),
            "draft stays open for further edits"
        );
    }

    #[test]
    fn native_interaction_rearms_the_playback_cursor() {
        let mut h = test_handle(800, 600, 1.0);
        h.core.cursor_hidden = true;
        h.core.effects.clear();
        h.pointer_activity();
        assert!(!h.core.cursor_hidden);
        assert!(matches!(
            h.core.effects.last(),
            Some(contract::CoreEffect::SetCursor(kind)) if *kind != contract::CursorKind::Hidden
        ));
        h.core.cursor_hide_at = Some(Instant::now());
        h.pointer_activity();
        assert!(h.core.cursor_hide_at.is_none());
    }

    #[test]
    fn video_playback_options_cross_the_settings_form() {
        let mut h = test_handle(800, 600, 1.0);
        assert!(h.settings_form().deinterlace);
        assert!(!h.settings_form().movie_night_mode);
        h.core.settings.movie_night_mode = true;
        let audio = h.settings_form();
        assert!(audio.movie_night_mode);
        assert!(fold_settings_form(&Default::default(), &audio, audio.refresh_hz).movie_night_mode);
        for (shown, _) in blaze_app_core::settings::SoundPicture::ALL {
            h.core.settings.sound_picture = shown;
            let form = h.settings_form();
            let folded = fold_settings_form(&Default::default(), &form, form.refresh_hz);
            assert_eq!(folded.sound_picture, shown);
        }
        assert!(!h.settings_form().continuous_episodes);
        assert!(!h.settings_form().slideshow_motion);
        h.core.settings.slideshow_motion = true;
        h.core.settings.continuous_episodes = true;
        h.core.settings.deinterlace = false;
        let form = h.settings_form();
        assert!(!form.deinterlace);
        assert!(
            fold_settings_form(&Default::default(), &form, form.refresh_hz).continuous_episodes
        );
        assert!(!fold_settings_form(&Default::default(), &form, form.refresh_hz).deinterlace);
    }

    #[test]
    fn cursor_modes_cross_the_settings_form_in_picker_order() {
        use blaze_app_core::settings::CursorAutoHide::{Always, Never, Playback};
        let mut h = test_handle(800, 600, 1.0);
        for (tag, mode) in [(0, Always), (1, Playback), (2, Never)] {
            h.core.settings.cursor_auto_hide = mode;
            let form = h.settings_form();
            assert_eq!(form.cursor_auto_hide, tag);
            let folded = fold_settings_form(&Default::default(), &form, form.refresh_hz);
            assert_eq!(folded.cursor_auto_hide, mode);
        }
    }

    /// NS2 item 5: the Settings form fold — encodings map both ways, out-of-range values
    /// clamp, the max-speed ceiling means "uncapped", and fields the form doesn't expose
    /// (the remembered fullscreen state) are preserved. Pure — never touches settings.toml.
    #[test]
    fn settings_form_folds_back_with_clamps() {
        use blaze_app_core::settings::ScrollAction;
        let h = test_handle(800, 600, 1.0);
        let mut form = h.settings_form();

        form.recursive = !form.recursive;
        form.start_speed = 999.0; // clamps to 60
        form.scroll_action = 1; // zoom
        form.max_fps = form.refresh_hz; // ceiling = uncapped
        form.picker_fixed = true;
        form.picker_dir = "/photos".to_string();

        let folded = fold_settings_form(&h.core.settings, &form, form.refresh_hz);
        assert_eq!(folded.start_speed, 60.0);
        assert_eq!(folded.scroll_action, ScrollAction::Zoom);
        assert_eq!(folded.max_advance_rate, 0, "slider ceiling = uncapped");
        assert_eq!(folded.picker_dir.as_deref(), Some(Path::new("/photos")));
        assert_ne!(folded.recursive, h.core.settings.recursive);
        assert_eq!(
            folded.fullscreen, h.core.settings.fullscreen,
            "unexposed field preserved"
        );
    }

    /// Task #46: the appearance preference + both letterbox fills cross the form both
    /// ways, and an out-of-range appearance byte falls back to System.
    #[test]
    fn settings_form_carries_the_appearance_fields() {
        use blaze_app_core::settings::AppearanceMode;
        let mut h = test_handle(800, 600, 1.0);
        // Pin the field: `new_host` loads the REAL settings.toml, so asserting the
        // shipped default here would fail on any machine where the owner has picked
        // a theme (it did — the 2026-07-03 light-mode smoke).
        h.core.settings.appearance_mode = AppearanceMode::System;
        let mut form = h.settings_form();
        assert_eq!(form.appearance_mode, 0, "System crosses the form as 0");

        form.appearance_mode = 1; // light
        form.letterbox_r = 5;
        form.letterbox_light_r = 250;
        form.model_color_g = 99;
        form.model_cut_color_r = 201;
        form.model_spin_rpm = 0.0; // out of range: clamped
        let folded = fold_settings_form(&h.core.settings, &form, form.refresh_hz);
        assert_eq!(folded.appearance_mode, AppearanceMode::Light);
        assert_eq!(folded.letterbox[0], 5);
        assert_eq!(folded.letterbox_light[0], 250);
        assert_eq!(folded.model_color[1], 99);
        assert_eq!(folded.model_cut_color[0], 201);
        assert_eq!(
            folded.model_spin_rpm,
            blaze_app_core::settings::MODEL_SPIN_RPM_MIN
        );
        // And back out through the getter.
        let mut h2 = test_handle(800, 600, 1.0);
        h2.core.settings = folded;
        let out = h2.settings_form();
        assert_eq!(out.appearance_mode, 1);
        assert_eq!(out.letterbox_light_r, 250);

        form.appearance_mode = 99; // garbage byte → System
        let folded = fold_settings_form(&h.core.settings, &form, form.refresh_hz);
        assert_eq!(folded.appearance_mode, AppearanceMode::System);
    }

    #[test]
    fn prompt_placeholder_tracks_the_actual_instruction() {
        for limit in blaze_app_core::prompt::LENGTH_PRESETS {
            let prompt = blaze_app_core::prompt::build_prompt(&Default::default(), None, limit);
            assert_eq!(describe_instruction(limit), prompt);
        }
    }

    /// Task #44: the AI-describe fields cross the FFI form and fold back — the backend enum
    /// encoding, the endpoint/model/prompt strings (empty prompt → `None`), and the response
    /// cap. Pure — never touches settings.toml.
    #[test]
    fn settings_form_carries_how_much_of_a_library_is_downloaded() {
        use blaze_app_core::settings::Downloads;
        let mut h = test_handle(800, 600, 1.0);
        assert_eq!(h.settings_form().library_downloads, 1, "automatic at first");
        for (n, to) in [
            (0, Downloads::Conserve),
            (1, Downloads::Automatic),
            (2, Downloads::Full),
        ] {
            let mut form = h.settings_form();
            form.library_downloads = n;
            let folded = fold_settings_form(&h.core.settings, &form, form.refresh_hz);
            assert_eq!(folded.library_downloads, to);
            h.core.settings = folded;
            assert_eq!(h.settings_form().library_downloads, n);
        }
    }

    /// It happened: a test of the settings left an album in the settings of whoever ran it.
    #[test]
    fn a_test_never_writes_the_real_settings() {
        let read = |name: &str| {
            let dir = blaze_app_core::config_dir()?;
            std::fs::read(dir.join(name)).ok()
        };
        let before = (read("settings.toml"), read("keymap.toml"));
        let mut h = test_handle(800, 600, 1.0);
        h.set_album_slot(1, "a test wrote this".into());
        h.core.apply_keymap(h.core.keymap.clone());
        h.core.geometry_save_at = Some(h.core.now);
        h.core.tick();
        assert!(before == (read("settings.toml"), read("keymap.toml")));
    }

    /// Settings > Quick Sort > Photos Library.
    #[test]
    fn an_album_has_one_key_and_can_be_cleared() {
        let mut h = test_handle(800, 600, 1.0);
        let keys = |h: &AppCoreHandle| (0..4).map(|i| h.album_slot_taken(i)).collect::<Vec<_>>();
        assert_eq!(keys(&h), [false; 4]);
        h.set_album_slot(1, "a".into());
        h.set_album_slot(2, "b".into());
        h.set_album_slot(3, "a".into());
        assert_eq!(
            keys(&h),
            [false, false, true, true],
            "a moved to the last key"
        );
        assert_eq!(h.album_slot_title(3), "", "the library isn't open");
        h.set_album_slot(2, String::new());
        assert_eq!(keys(&h), [false, false, false, true]);
        h.quick_sort_clear_all();
        assert!(h.album_slot_taken(3), "that button is about the folders");
        h.clear_album_slots();
        h.set_album_slot(99, "a".into());
        assert_eq!(keys(&h), [false; 4]);
    }

    #[test]
    fn settings_form_carries_the_date_while_moving() {
        use blaze_app_core::settings::PassingDate;
        let mut h = test_handle(800, 600, 1.0);
        assert_eq!(
            h.settings_form().passing_date,
            1,
            "as the system writes it at first"
        );
        for (n, to) in [
            (0, PassingDate::Off),
            (1, PassingDate::System),
            (2, PassingDate::Iso),
            (3, PassingDate::MonthFirst),
            (4, PassingDate::DayFirst),
        ] {
            let mut form = h.settings_form();
            form.passing_date = n;
            h.core.settings = fold_settings_form(&h.core.settings, &form, form.refresh_hz);
            assert_eq!(h.core.settings.passing_date, to);
            assert_eq!(
                (h.settings_form().passing_date, h.date_passing_style()),
                (n, n)
            );
        }
    }

    #[test]
    fn settings_form_carries_the_describe_fields() {
        use blaze_app_core::settings::DescribeBackend;
        let mut h = test_handle(800, 600, 1.0);
        h.core.settings.describe_backend = DescribeBackend::Auto;
        let mut form = h.settings_form();
        assert_eq!(form.describe_backend, 0, "Auto crosses as 0");

        form.describe_backend = 2; // local endpoint
        form.describe_endpoint = "http://gremlin:1234/v1".to_string();
        form.describe_model = "qwen2.5-vl".to_string();
        form.describe_prompt = "  Custom prompt  ".to_string();
        form.describe_max_tokens = 1024;
        form.describe_auto = true;
        let folded = fold_settings_form(&h.core.settings, &form, form.refresh_hz);
        assert_eq!(folded.describe_backend, DescribeBackend::LocalEndpoint);
        assert_eq!(folded.describe_endpoint, "http://gremlin:1234/v1");
        assert_eq!(folded.describe_model, "qwen2.5-vl");
        assert_eq!(
            folded.describe_prompt.as_deref(),
            Some("Custom prompt"),
            "trimmed"
        );
        assert_eq!(folded.describe_max_tokens, 1024);
        assert!(folded.describe_auto);

        // Empty prompt folds to None (use the built-in instruction).
        form.describe_prompt = "   ".to_string();
        let folded = fold_settings_form(&h.core.settings, &form, form.refresh_hz);
        assert_eq!(folded.describe_prompt, None);

        // Round-trips back out through the getter.
        let mut h2 = test_handle(800, 600, 1.0);
        h2.core.settings = folded;
        let out = h2.settings_form();
        assert_eq!(out.describe_backend, 2);
        assert_eq!(out.describe_endpoint, "http://gremlin:1234/v1");
        assert_eq!(out.describe_prompt, "", "None crosses as empty");
    }

    // ── Session-video audio: the owned off-main decoder seam (plan §7/1E) ──
    //
    // These exercise the usize-pointer FFI (open/read/seek/state/free) + the
    // global stash directly, the way the Swift `OwnedAudioDecoder` will on its
    // feeder queue. The `AUDIO_STASH` is one global slot, so the tests serialize
    // through `AUDIO_TEST_LOCK` (cargo runs tests in parallel by default).
    #[cfg(feature = "ffvideo")]
    mod session_audio {
        use super::*;
        use blaze_app_core::video::VideoInput;
        use std::sync::{Arc, Mutex};

        static AUDIO_TEST_LOCK: Mutex<()> = Mutex::new(());

        fn stash_present(session_id: u64) -> bool {
            AUDIO_STASH
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|open| open.session_id == session_id)
        }

        /// A valid audio container (the blaze-decode AAC-tone fixture) as in-RAM
        /// bytes — no path, so the test is location-independent.
        fn valid_input() -> VideoInput {
            let bytes =
                include_bytes!("../../blaze-decode/tests/fixtures/video/color_with_tone.mp4");
            VideoInput::Bytes {
                data: Arc::new(bytes.to_vec()),
                name: "clip.mp4".into(),
            }
        }

        /// The audit's consume-on-failure bug (plan §3/§7/1E): a failed open must
        /// LEAVE the stash so the host can retry without the core re-issuing the
        /// effect. Garbage bytes fail to open; the stash survives.
        #[test]
        fn open_failure_keeps_the_stash_for_retry() {
            let _g = AUDIO_TEST_LOCK.lock().unwrap();
            let junk = VideoInput::Bytes {
                data: Arc::new(vec![0x77u8; 4096]),
                name: "junk.mp4".into(),
            };
            stash_audio_input(101, AudioFrom::Film(junk), None, false);
            assert_eq!(open_stashed_session_audio(101), 0, "junk fails to open");
            assert!(stash_present(101), "stash survives a failed open");
            // A mismatched session id never opens someone else's stash.
            assert_eq!(open_stashed_session_audio(999), 0);
            assert!(stash_present(101), "and leaves it in place");
            *AUDIO_STASH.lock().unwrap() = None; // clean up the slot
        }

        #[test]
        fn poster_audio_choice_opens_the_requested_stream_without_a_live_switch() {
            let _g = AUDIO_TEST_LOCK.lock().unwrap();
            let input = VideoInput::Bytes {
                data: Arc::new(
                    include_bytes!("../../blaze-decode/tests/fixtures/video/multitrack.mkv")
                        .to_vec(),
                ),
                name: "clip.mkv".into(),
            };
            stash_audio_input(404, AudioFrom::Film(input), Some(2), true);
            assert_eq!(open_stashed_session_audio(405), 0);
            let ptr = open_stashed_session_audio(404);
            assert_ne!(ptr, 0);
            assert_eq!(session_audio_stream_index(ptr), 2);
            // SAFETY: this test owns the live decoder up to the free below.
            let night = || unsafe { (&*(ptr as *const SessionAudioDecoder)).inner.night_mode() };
            assert!(night());
            assert!(session_audio_set_track(ptr, 1));
            assert_eq!(session_audio_stream_index(ptr), 1);
            assert!(night(), "track switch keeps night mode");
            session_audio_free(ptr);
        }

        /// Success consumes the stash and yields a live pointer; the full
        /// lifecycle (rate/channels/read → Eof → free) runs off the handle.
        #[test]
        fn open_success_consumes_stash_and_streams_to_eof() {
            let _g = AUDIO_TEST_LOCK.lock().unwrap();
            stash_audio_input(202, AudioFrom::Film(valid_input()), None, false);
            let ptr = open_stashed_session_audio(202);
            assert_ne!(ptr, 0, "the fixture opens");
            assert!(!stash_present(202), "consumed on success");

            assert!(session_audio_rate(ptr) >= 22_050);
            assert!(session_audio_channels(ptr) >= 1);
            assert_eq!(session_audio_state(ptr), 0, "Ok: more to read");

            let first = session_audio_read(ptr, 4800);
            assert!(!first.is_empty(), "real audio");
            // Drain to the end.
            while !session_audio_read(ptr, 48_000).is_empty() {}
            assert_eq!(session_audio_state(ptr), 1, "clean EOF, not Failed");

            session_audio_free(ptr); // exactly once
        }

        /// A song goes the same way, on its own input, and says how long it is.
        #[test]
        fn a_song_opens_says_its_length_and_ends() {
            let _g = AUDIO_TEST_LOCK.lock().unwrap();
            let path = std::env::temp_dir().join(format!("blaze-song-{}.wav", std::process::id()));
            let (rate, frames) = (8_000u32, 4_000u32); // half a second, mono, 16 bits
            let mut wav = b"RIFF".to_vec();
            wav.extend((36 + frames * 2).to_le_bytes());
            wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
            wav.extend(rate.to_le_bytes());
            wav.extend((rate * 2).to_le_bytes());
            wav.extend(b"\x02\0\x10\0data");
            wav.extend((frames * 2).to_le_bytes());
            wav.extend(vec![0; frames as usize * 2]);
            std::fs::write(&path, wav).unwrap();

            let song = blaze_app_core::AudioInput::file(&path);
            stash_audio_input(505, AudioFrom::Song(song), None, false);
            let ptr = open_stashed_session_audio(505);
            assert_ne!(ptr, 0);
            assert!((session_audio_length(ptr) - 0.5).abs() < 0.01);
            assert!(!session_audio_set_track(ptr, 0), "it has no other tracks");
            let mut heard = 0;
            loop {
                let n = session_audio_read(ptr, 1_000).len();
                if n == 0 {
                    break;
                }
                heard += n;
            }
            assert_eq!(heard, 4_000 * session_audio_channels(ptr) as usize);
            assert_eq!(session_audio_state(ptr), 1, "the end, not a failure");
            session_audio_free(ptr);
            assert_eq!(session_audio_length(0), 0.0);
            std::fs::remove_file(path).ok();
        }

        /// R12: a decoder error is a DISTINCT state, never a clean EOF. A null
        /// pointer (the host's "no decoder" sentinel) reads as Failed, not Eof —
        /// so a corrupt/absent tail is never mistaken for the end of the stream.
        #[test]
        fn state_maps_failure_apart_from_eof() {
            let _g = AUDIO_TEST_LOCK.lock().unwrap();
            assert_eq!(session_audio_state(0), 2, "null → Failed");
            assert_eq!(session_audio_read(0, 4800).len(), 0, "null read is empty");
            assert_eq!(session_audio_rate(0), 0);
            assert_eq!(session_audio_channels(0), 0);
            session_audio_free(0); // null free is a no-op
        }

        /// Seek repositions the owned decoder and returns a plausible landing
        /// anchor; reads continue afterward (the post-seek clock epoch).
        #[test]
        fn owned_decoder_seeks_and_continues() {
            let _g = AUDIO_TEST_LOCK.lock().unwrap();
            stash_audio_input(303, AudioFrom::Film(valid_input()), None, false);
            let ptr = open_stashed_session_audio(303);
            assert_ne!(ptr, 0);
            let _ = session_audio_read(ptr, 4800); // establish origin
            let anchor = session_audio_seek(ptr, 0.5);
            assert!(anchor >= 0.0, "landing anchor is a real position");
            assert_eq!(session_audio_state(ptr), 0, "still Ok after seek");
            session_audio_free(ptr);
        }
    }

    // ---- The Video tab's subtitle form (task #90.4) --------------------------------

    /// The round trip that keeps a tuned look tuned. Every axis, including the ones the
    /// FFI has to reshape (Option<String>, Option<Shadow>, four [u8; 4] colours).
    #[test]
    fn a_subtitle_style_survives_the_form_round_trip() {
        let want = blaze_app_core::subtitle::SubtitleStyle {
            font_family: Some("Verdana".into()),
            size_pct: 0.061,
            picture_scale: 0.72,
            color: [255, 240, 10, 220],
            outline_ratio: 0.04,
            outline_color: [10, 20, 30, 250],
            shadow: Some(blaze_app_core::subtitle::Shadow {
                dx_ratio: 0.03,
                dy_ratio: 0.042,
                blur_ratio: 0.051,
                color: [1, 2, 3, 180],
            }),
            background: [4, 5, 6, 153],
            background_radius_ratio: 0.007,
            background_pad_ratio: 0.009,
            vertical_offset_pct: -0.11,
            max_line_pct: 0.83,
            line_spacing: 1.35,
            opacity: 0.65,
        };
        let got = fold_subtitle_style_form(&want, &subtitle_style_to_form(&want));
        assert_eq!(got, want);
    }

    #[test]
    fn picture_slider_matches_the_config_bounds() {
        let mut form = subtitle_style_defaults();
        assert_eq!(form.picture_scale, 1.0);
        form.picture_scale = 0.0;
        let clamped = fold_subtitle_style_form(&Default::default(), &form).clamped();
        assert_eq!(clamped.picture_scale, subtitle_min_picture_scale());
        form.picture_scale = 2.0;
        let clamped = fold_subtitle_style_form(&Default::default(), &form).clamped();
        assert_eq!(clamped.picture_scale, subtitle_max_picture_scale());
    }

    /// The master opacity crosses the form; the text colour's own alpha does not (it has
    /// no control) and is preserved from the base. Fading the glyphs alone would make them
    /// translucent onto their own outline — see `SubtitleStyle::opacity`.
    #[test]
    fn the_master_opacity_crosses_and_the_text_alpha_is_preserved() {
        let base = blaze_app_core::subtitle::SubtitleStyle {
            color: [255, 255, 255, 200], // a config-set text alpha, no control for it
            opacity: 1.0,
            ..Default::default()
        };
        let mut form = subtitle_style_to_form(&base);
        assert_eq!(form.opacity, 1.0);
        form.opacity = 0.4; // the user drags Opacity
        let got = fold_subtitle_style_form(&base, &form);
        assert_eq!(got.opacity, 0.4, "the master lands");
        assert_eq!(
            got.color[3], 200,
            "...and the text's own alpha is untouched"
        );
    }

    /// ⚠ The reason the fold takes a `base`. The radius and padding have no controls (a
    /// good rounded corner is a look, not a preference — owner, 2026-07-15), so without
    /// the base every edit in the pane would silently reset a hand-tuned config value.
    #[test]
    fn fields_with_no_control_survive_an_edit() {
        let tuned = blaze_app_core::subtitle::SubtitleStyle {
            background_radius_ratio: 0.44,
            background_pad_ratio: 0.55,
            ..Default::default()
        };
        let mut form = subtitle_style_to_form(&tuned);
        form.size_pct = 0.09; // the user drags the size slider
        form.picture_scale = 0.65;
        let got = fold_subtitle_style_form(&tuned, &form);
        assert_eq!(got.picture_scale, 0.65);
        assert_eq!(got.size_pct, 0.09, "the edit lands");
        assert_eq!(
            got.background_radius_ratio, 0.44,
            "...and the rest is preserved"
        );
        assert_eq!(got.background_pad_ratio, 0.55);
    }

    /// The px readouts the sliders show are on the REFERENCE_FONT_PX scale, not raw
    /// ratios — a slider labelled "0.06" is not a control anyone can use.
    #[test]
    fn the_form_carries_px_not_ratios() {
        let s = blaze_app_core::subtitle::SubtitleStyle {
            outline_ratio: 0.06,
            ..Default::default()
        };
        let f = subtitle_style_to_form(&s);
        assert!(
            (f.outline_px - 0.06 * blaze_app_core::subtitle::REFERENCE_FONT_PX).abs() < 0.01,
            "outline crosses as ~2.85 px, not 0.06: {}",
            f.outline_px
        );
    }

    /// The FFI cannot carry `Option<String>`, so "System" is `""` on the wire. It must
    /// mean exactly what an absent `font_family` means — not a hunt for a face named "".
    #[test]
    fn the_empty_font_name_round_trips_as_the_system_font() {
        let mut s = blaze_app_core::subtitle::SubtitleStyle::default();
        assert_eq!(s.font_family, None);
        assert_eq!(subtitle_style_to_form(&s).font_family, "", "None -> \"\"");

        // ...and back the other way, including the whitespace a text field could produce.
        for name in ["", "   "] {
            let mut f = subtitle_style_to_form(&s);
            f.font_family = name.into();
            assert_eq!(
                fold_subtitle_style_form(&s, &f).font(),
                None,
                "{name:?} = System"
            );
        }
        s.font_family = Some("Georgia".into());
        assert_eq!(subtitle_style_to_form(&s).font_family, "Georgia");
    }

    /// Turning a shadow off must not forget how it was tuned — the values ride across so
    /// toggling it back on restores the shadow you had, not the default one.
    #[test]
    fn a_shadow_toggled_off_keeps_its_values_for_when_it_comes_back() {
        let tuned = blaze_app_core::subtitle::Shadow {
            dx_ratio: 0.1,
            dy_ratio: 0.02,
            blur_ratio: 0.03,
            color: [9, 8, 7, 111],
        };
        let on = blaze_app_core::subtitle::SubtitleStyle {
            shadow: Some(tuned),
            ..Default::default()
        };
        let mut form = subtitle_style_to_form(&on);
        form.shadow_on = false;
        // Off means None...
        assert_eq!(fold_subtitle_style_form(&on, &form).shadow, None);
        // ...but the tuning survived the trip, so flipping it back returns what you had.
        form.shadow_on = true;
        assert_eq!(fold_subtitle_style_form(&on, &form).shadow, Some(tuned));
    }

    /// A style with no shadow still hands the pane usable slider values, rather than
    /// zeroes that would make "turn the shadow on" produce an invisible shadow.
    #[test]
    fn a_style_with_no_shadow_still_offers_default_shadow_values() {
        let none = blaze_app_core::subtitle::SubtitleStyle::default();
        assert_eq!(none.shadow, None);
        let f = subtitle_style_to_form(&none);
        assert!(!f.shadow_on);
        assert!(
            f.shadow_blur_px > 0.0,
            "a shadow you switch on must be visible, not an invisible no-op at zero"
        );
        assert!(f.shadow_a > 0);
    }

    /// The font list the picker renders: indexed, and out-of-range degrades to "" (the
    /// system font) rather than panicking across the FFI.
    #[test]
    fn the_font_list_is_indexable_and_total() {
        let n = subtitle_font_count();
        assert!(n > 0);
        for i in 0..n {
            assert!(!subtitle_font_name(i).is_empty());
        }
        assert_eq!(
            subtitle_font_name(n),
            "",
            "past the end = System, not a panic"
        );
        assert_eq!(subtitle_font_name(9999), "");
    }

    /// The pane echoes its form back on open; that echo must never reach the disk. The
    /// no-op guard is what stops it — and it has to survive the clamp, since the form
    /// arrives unclamped and the saved value is clamped.
    #[test]
    fn a_saved_style_round_trips_to_itself_so_the_open_echo_is_a_no_op() {
        let saved = blaze_app_core::subtitle::SubtitleStyle::default().clamped();
        let echoed = fold_subtitle_style_form(&saved, &subtitle_style_to_form(&saved)).clamped();
        assert_eq!(echoed, saved, "opening the pane must not look like an edit");
    }
}
