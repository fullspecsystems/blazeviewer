//! The **Windows** native windowed-mode menu bar, plus the shared cross-platform menu model.
//!
//! Built with [`muda`] — a real Windows `HMENU`. The menu exists **only in windowed mode**;
//! fullscreen is the chrome-free "speed mode" and stays menu-free. A native OS menu is
//! OS-drawn and present only when windowed, so it's **perf-neutral** (see `CLAUDE.md`).
//! macOS ships the native SwiftUI host (which builds its own AppKit menu); Linux draws an
//! egui menu (`panels_ui`). Both consume the dependency-free model in this module — the
//! id → [`action_for`] mapping, the group/row spec, and the keyboard-nav state machine — so
//! only the native muda *construction* ([`build_menu`]) is Windows-specific. (The `#[cfg(windows)]`
//! split that stops Linux compiling `build_menu` + muda at all is a follow-up — task #73.)
//!
//! Clicks emit a [`muda::MenuEvent`] carrying the item's id; `main.rs` polls the event
//! channel in `about_to_wait`, maps the id to an action via the pure [`action_for`]
//! (unit-tested here), and calls the **same `App` methods the keyboard already calls**.
//!
//! **Shortcuts.** Windows shows shortcuts as right-aligned label hints (`"Open File…\tO"`)
//! with no real accelerator registered — the winit key handler owns those keys, and a
//! registered accelerator would double-fire.

use blaze_app_core::command_target::{FileCommand, FileCommands};
use blaze_app_core::media::Media;
use muda::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};

use crate::action::Action;
use crate::keymap::Keymap;
use crate::text_menu;

/// Show a file in the program that the system has for folders. On Linux that's a different one for each desktop.
const SHOW_IN_FILES: &str = if cfg!(windows) {
    "Show in File Explorer"
} else {
    "Show in File Manager"
};
const SHOW_EXPORT_IN_FILES: &str = if cfg!(windows) {
    "Show Last Export in File Explorer"
} else {
    "Show Last Export in File Manager"
};

/// A folder on another computer (task #432), as each system calls it. The same words as the row in Browse's sidebar.
pub const CONNECT_TO_SERVER: &str = if cfg!(windows) {
    "Map Network Drive\u{2026}"
} else {
    "Connect to Server\u{2026}"
};

/// Stable string ids for the menu items. Kept in one place so the builder and the
/// dispatcher ([`action_for`]) can never drift apart.
/// Whether this build hears speech, so the Transcript tab and its command exist (task #293).
fn transcripts_offered() -> bool {
    cfg!(feature = "speech")
}

pub mod ids {
    pub const OPEN_FILE: &str = "open_file";
    pub const OPEN_FOLDER: &str = "open_folder";
    pub const CANCEL_SCAN: &str = "cancel_scan";
    pub const SAVE_ROTATION: &str = "save_rotation";
    pub const EXPORT: &str = "export";
    pub const REVEAL_LAST_EXPORT: &str = "reveal_last_export";
    pub const REVEAL: &str = "reveal";
    pub const DELETE: &str = "delete";
    pub const DELETE_PERMANENTLY: &str = "delete_permanently";
    pub const SETTINGS: &str = "settings";
    /// Configure Slots…, at the foot of both Quick Sort flyouts: Settings on its Quick Sort tab.
    pub const QUICK_SORT_SETTINGS: &str = "quick_sort_settings";
    pub const EXIT: &str = "exit";

    pub const UNDO: &str = "undo";
    pub const COPY: &str = "copy";
    pub const COPY_PATH: &str = "copy_path";
    pub const COPY_IMAGE_DETAILS: &str = "copy_image_details";
    /// Matches `Action::CopyImageText.id()` so the Mac host's raw-id path agrees.
    pub const COPY_IMAGE_TEXT: &str = "copy_text";
    /// Context menu only (task #182): copy the selected PDF text.
    pub const COPY_PDF_TEXT: &str = "copy_pdf_text";
    /// Context menu only (task #182): copy the picture even when text is selected.
    pub const COPY_PAGE_IMAGE: &str = "copy_page_image";
    /// Edit ▸ Select Checked Files (task #361): the checked files Browse lists, selected.
    pub const SELECT_CHECKED: &str = "select_checked";
    /// File ▸ New Folder and View ▸ Show Sidebar (tasks #360, #260): Browse's.
    pub const NEW_FOLDER: &str = "new_folder";
    pub const PUT_CHECKED_MOVE: &str = "put_checked_move";
    pub const PUT_CHECKED_COPY: &str = "put_checked_copy";
    pub const BROWSE_SIDEBAR: &str = "browse_sidebar";
    /// View ▸ Browse (task #260), while Browse is behind its switch only there.
    pub const BROWSE: &str = "browse";
    // AI generation metadata (task #137) — ids match the corresponding `Action::*.id()`.
    pub const COPY_GEN_PROMPT: &str = "copy_gen_prompt";
    pub const COPY_GEN_DATA: &str = "copy_gen_data";
    // AI image description (task #44) — ids match the corresponding `Action::*.id()`.
    pub const DESCRIBE: &str = "describe";
    pub const ASK_IMAGE: &str = "ask_image";
    pub const COPY_DESCRIPTION: &str = "copy_description";

    pub const FIT: &str = "fit";
    pub const FILL: &str = "fill";
    pub const ORIGINAL: &str = "original";
    pub const ZOOM_IN: &str = "zoom_in";
    pub const ZOOM_OUT: &str = "zoom_out";
    pub const FULLSCREEN: &str = "fullscreen";
    pub const RECURSIVE: &str = "recursive";
    /// Matches `Action::ShowArchives.id()` (task #104).
    pub const SHOW_ARCHIVES: &str = "show_archives";
    /// Matches `Action::ShowAudio.id()` (task #179).
    pub const SHOW_AUDIO: &str = "show_audio";
    /// View ▸ Show: a kind of files without an action of its own, followed by its number (task #290).
    pub const SHOW_KIND_PREFIX: &str = "show_kind_";
    /// Matches `Action::PlayFolder.id()` (task #179).
    pub const PLAY_FOLDER: &str = "play_folder";
    /// Matches `Action::ShowTranscript.id()` (task #293).
    pub const TRANSCRIPT: &str = "show_transcript";
    pub const REFRESH: &str = "refresh";
    pub const SLIDESHOW: &str = "slideshow";
    pub const SLIDESHOW_FASTER: &str = "slideshow_faster";
    pub const EXPORT_MODE: &str = "export_mode";
    pub const SLIDESHOW_SLOWER: &str = "slideshow_slower";
    /// Matches `Action::ToggleToolbar.id()` (task #61).
    pub const TOOLBAR: &str = "toggle_toolbar";
    pub const INFO: &str = "info";
    pub const FULL_EXIF: &str = "full_exif";
    pub const FOLDER_TREE: &str = "folder_tree";
    pub const TOGGLE_PANELS: &str = "toggle_panels";
    pub const OPEN_PARENT: &str = "open_parent";
    pub const PREV_FOLDER: &str = "prev_folder";
    pub const GO_TO_PAGE: &str = "go_to_page";
    pub const GO_TO_FIRST: &str = "go_to_first";
    pub const GO_TO_LAST: &str = "go_to_last";
    pub const NEXT_FOLDER: &str = "next_folder";

    pub const NEXT: &str = "next";
    pub const PREVIOUS: &str = "previous";
    pub const RANDOM: &str = "random";
    pub const RANDOM_PREV: &str = "random_prev";
    pub const ROTATE_RIGHT: &str = "rotate_right";
    pub const ROTATE_LEFT: &str = "rotate_left";
    pub const COMPARE_PIN: &str = "compare_pin";
    pub const COMPARE_TOGGLE: &str = "compare_toggle";
    pub const PLAY_PAUSE: &str = "play_pause";
    pub const FRAME_NEXT: &str = "frame_next";
    pub const CHAPTER_PREV: &str = "chapter_prev";
    pub const CHAPTER_NEXT: &str = "chapter_next";
    pub const SPEED_SLOWER: &str = "speed_slower";
    pub const SPEED_FASTER: &str = "speed_faster";
    /// Playback > Speed: `"speed:4"` is the fifth speed on offer (task #201).
    pub const SPEED_PREFIX: &str = "speed:";
    pub const FRAME_PREV: &str = "frame_prev";
    pub const MUTE_LIVE_AUDIO: &str = "mute_live_audio";
    pub const TOGGLE_SUBTITLES: &str = "toggle_subtitles";
    pub const SUBTITLE_CYCLE: &str = "subtitle_cycle";

    /// Prefix for the Playback ▸ Subtitle Track flyout's **dynamic** ids
    /// (`"subtitle_track:3"` → picker row 3). Every other id in this module is a constant,
    /// because every other item exists for the life of the menu; these are rebuilt per file,
    /// so the row index has to ride in the id itself. Parsed back by
    /// [`subtitle_track_row`] — the only place that knows the encoding.
    pub const SUBTITLE_TRACK_PREFIX: &str = "subtitle_track:";
    /// Prefix for the Playback ▸ Audio Track flyout's dynamic ids (task #99) — same
    /// scheme, parsed back by [`audio_track_row`].
    pub const AUDIO_TRACK_PREFIX: &str = "audio_track:";
    /// Matches `Action::AudioNext.id()` (the Linux egui bar's cycle item; the native
    /// bars answer "which track" with the flyout instead).
    pub const AUDIO_CYCLE: &str = "audio_next";

    /// File ▸ Move Selected To: `"sort_selected:3"` is slot 3, from 0 (task #259).
    pub const SORT_SELECTED_PREFIX: &str = "sort_selected:";

    pub const DOCUMENTATION: &str = "documentation";
    pub const HELP: &str = "help";
    pub const ABOUT: &str = "about";
}

/// The picker row a dynamic subtitle-track id names (`"subtitle_track:3"` → `Some(3)`), or
/// `None` for any other id — including a malformed one, which is simply ignored the way
/// [`action_for`] ignores an unknown id.
///
/// **The row is an index into `AppCore::subtitle_picker_rows`**, which is the same list
/// `Shift+C` and the Mac's popover walk. That is the whole contract: the flyout may *hide*
/// rows (it omits `Off`, which its own toggle owns) but must never renumber them, or a click
/// would select a different track than the one it read.
pub fn subtitle_track_row(id: &str) -> Option<usize> {
    id.strip_prefix(ids::SUBTITLE_TRACK_PREFIX)?.parse().ok()
}

/// The session travels with each row, so a queued click cannot seek a new file.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub fn chapter_row(id: &str) -> Option<(u64, usize)> {
    let (session, index) = id.strip_prefix("chapter:")?.split_once(':')?;
    Some((session.parse().ok()?, index.parse().ok()?))
}

/// Queued title selections carry the deck generation, not the video session.
pub fn title_row(id: &str) -> Option<(u64, usize)> {
    let (deck, row) = id.strip_prefix("title:")?.split_once(':')?;
    Some((deck.parse().ok()?, row.parse().ok()?))
}

/// The picker row a dynamic audio-track id names (`"audio_track:2"` → `Some(2)`), or
/// `None` for any other id. **The row indexes `AppCore::audio_picker_rows`** — the same
/// list `A`/`Shift+A` cycle and the Mac's flyout walk, and unlike the subtitle list it
/// has no synthetic rows (no `Off`, no `Automatic`), so the flyout shows every row and
/// the indices are naturally canonical.
pub fn audio_track_row(id: &str) -> Option<usize> {
    id.strip_prefix(ids::AUDIO_TRACK_PREFIX)?.parse().ok()
}

/// Playback > Speed (task #201): slower, faster and the list.
pub struct SpeedMenu {
    pub menu: Submenu,
    steps: [MenuItem; 2],
    rows: Vec<CheckMenuItem>,
}

impl SpeedMenu {
    fn new(keymap: &Keymap) -> SpeedMenu {
        let step =
            |id, label, action| MenuItem::with_id(id, labeled(keymap, label, action), false, None);
        let steps = [
            step(ids::SPEED_SLOWER, "Slower", Action::SpeedSlower),
            step(ids::SPEED_FASTER, "Faster", Action::SpeedFaster),
        ];
        let row = |(i, speed): (usize, &f32)| {
            let label = blaze_app_core::playback_speed::label(*speed);
            CheckMenuItem::with_id(
                format!("{}{i}", ids::SPEED_PREFIX),
                label,
                false,
                false,
                None,
            )
        };
        let speeds = blaze_app_core::playback_speed::SPEEDS.iter().enumerate();
        let rows: Vec<_> = speeds.map(row).collect();
        let menu = Submenu::new("Speed", true);
        let _ = menu.append_items(&[&steps[0], &steps[1], &PredefinedMenuItem::separator()]);
        for row in &rows {
            let _ = menu.append(row);
        }
        SpeedMenu { menu, steps, rows }
    }

    /// Tick the speed of what's playing, or `None` when nothing does.
    pub fn show(&self, speed: Option<f32>) {
        for step in &self.steps {
            step.set_enabled(speed.is_some());
        }
        for (row, one) in self.rows.iter().zip(blaze_app_core::playback_speed::SPEEDS) {
            row.set_enabled(speed.is_some());
            row.set_checked(speed == Some(one));
        }
    }
}

/// The place in the list of speeds that a menu id names.
pub fn speed_row(id: &str) -> Option<usize> {
    id.strip_prefix(ids::SPEED_PREFIX)?.parse().ok()
}

/// One row of the Playback ▸ Subtitle Track flyout, as a shell-neutral model.
///
/// The flyout's *rules* live here as a pure function ([`subtitle_track_rows`]) rather than
/// inside the muda construction, so they can be unit-tested without a menu, a window, or an
/// OS. The Windows builder just walks this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackRow {
    /// A pickable track: its **canonical picker index**, its label, and whether it is what
    /// is on screen right now.
    Track {
        row: usize,
        label: String,
        active: bool,
    },
    /// A divider (under `Automatic` — see below).
    Separator,
    /// A disabled explanatory line. Never a track, never clickable.
    Note(&'static str),
}

/// Build the Playback ▸ Subtitle Track flyout's rows from the core's picker list.
///
/// Three things this encodes, each of which was a defect somewhere first:
///
/// 1. **The tri-state is not collapsed.** "No Video", "Reading Tracks…" and "No Subtitle
///    Tracks" are three different answers. Saying "no subtitles" over a file whose probe
///    hasn't landed is a confident lie, and saying "reading tracks" over a photograph is
///    nonsense.
/// 2. **Row 0 (`Off`) is dropped, and every other row keeps its index.** The `Subtitles`
///    toggle above the flyout owns off/on; an `Off` row here would be a second, competing
///    answer to that question. Hiding a row is fine — renumbering would silently select the
///    wrong track (see [`subtitle_track_row`]).
/// 3. **`Automatic` gets a divider under it.** It is a different *kind* of answer from the
///    tracks below it ("you choose" vs "this one"), so it doesn't read as one of them.
pub fn subtitle_track_rows(
    picker: &[blaze_app_core::tracks::PickerRow],
    video_showing: bool,
    tracks_known: bool,
) -> Vec<TrackRow> {
    if !video_showing {
        return vec![TrackRow::Note("No Video")];
    }
    let rows: Vec<TrackRow> = picker
        .iter()
        .enumerate()
        .skip(1) // row 0 is Off — the toggle's job, not the flyout's
        .flat_map(|(row, r)| {
            let item = TrackRow::Track {
                row,
                label: r.label.clone(),
                active: r.active,
            };
            // The Automatic row is a different kind of answer from the tracks under it.
            if r.label == blaze_app_core::tracks::AUTOMATIC_ROW {
                vec![item, TrackRow::Separator]
            } else {
                vec![item]
            }
        })
        .collect();
    // Nothing but `Off` came back, which happens two ways: the probe hasn't landed (the list
    // is empty), or it landed and the file has no renderable track (`picker_choices` returns
    // a bare `[Off]`, since `Automatic` with nothing to resolve to would be a row that does
    // nothing). Only `tracks_known` tells those apart, and they are not the same answer.
    if rows.is_empty() {
        return vec![TrackRow::Note(if tracks_known {
            "No Subtitle Tracks"
        } else {
            "Reading Tracks…"
        })];
    }
    rows
}

/// Build the Playback ▸ Audio Track flyout's rows (task #99) — the audio twin of
/// [`subtitle_track_rows`], with two deliberate differences (both the macOS bar's shape):
/// no `Off`/`Automatic` rows exist to drop (you cannot turn audio *off* from a track
/// list — that's Mute — and "no choice" already *is* one of these rows: the default the
/// tick sits on), and therefore no separator either. The tri-state notes are the same
/// three honest answers, and every row keeps its canonical picker index.
///
/// `video_item` is "the displayed item is a video" — playing or **at its poster** — not
/// "a session is showing": the track list is a fact about the file, and hiding it until
/// playback claimed "No Video" over an obvious film (owner, 2026-07-17).
pub fn audio_track_rows(
    picker: &[blaze_app_core::tracks::PickerRow],
    video_item: bool,
    tracks_known: bool,
) -> Vec<TrackRow> {
    if !video_item {
        return vec![TrackRow::Note("No Video")];
    }
    let rows: Vec<TrackRow> = picker
        .iter()
        .enumerate()
        .map(|(row, r)| TrackRow::Track {
            row,
            label: r.label.clone(),
            active: r.active,
        })
        .collect();
    if rows.is_empty() {
        return vec![TrackRow::Note(if tracks_known {
            "No Audio Tracks"
        } else {
            "Reading Tracks…"
        })];
    }
    rows
}

/// A menu action — one per clickable item. Each maps to an operation the keyboard
/// already triggers; `main.rs` dispatches it to the matching `App` method. Keeping
/// the id→action step a pure function (no `App`, no muda) makes it unit-testable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    /// The context menu's Copy Text: the selected PDF text (task #182).
    CopyPdfText,
    /// The context menu's image copy, which never copies a text selection instead.
    CopyPageImage,
    OpenFile,
    OpenFolder,
    CancelScan,
    SaveRotation,
    Export,
    RevealLastExport,
    Reveal,
    Delete,
    DeletePermanently,
    Settings,
    /// Configure Slots…: Settings, opened on its Quick Sort tab.
    QuickSortSettings,
    /// Edit ▸ Select Checked Files: the checked files that Browse lists become its selection (task #361).
    SelectChecked,
    /// File ▸ Move (`true`) or Copy Checked Files Here (task #396): into the selected folder, or else the one listed.
    PutChecked(bool),
    /// File ▸ New Folder, in the folder Browse lists (task #360).
    NewFolder,
    /// View ▸ Show Sidebar: Browse's places and folders (task #260).
    BrowseSidebar,
    /// View ▸ Browse: show it or put it away (its key from the keymap, Ctrl+B unless changed).
    Browse,
    Exit,
    Undo,
    Copy,
    CopyPath,
    CopyImageDetails,
    CopyImageText,
    CopyGenerationPrompt,
    CopyGenerationData,
    /// File ▸ Quick Sort ▸ *slot* (task #136) — carries the slot index, since the flyout's
    /// rows are built from the user's configured folders rather than a fixed item list.
    QuickSort(u8),
    /// Select, Show Selected, Select All, Deselect All and Delete Selected (task #259).
    Selection(Action),
    /// File ▸ Move Selected To ▸ *slot*.
    SortSelected(u8),
    DescribeImage,
    AskImage,
    CopyDescription,
    Fit,
    Fill,
    Original,
    ZoomIn,
    ZoomOut,
    Fullscreen,
    Recursive,
    ShowArchives,
    ShowAudio,
    /// View ▸ Show: the viewer stops on this kind of files, or passes over them.
    ShowKind(Media),
    /// What belongs to the text on the screen (task #173).
    Text(text_menu::Command),
    PlayFolder,
    ShowTranscript,
    Refresh,
    Slideshow,
    SlideshowFaster,
    SlideshowSlower,
    ExportMode,
    ToggleToolbar,
    Info,
    FullExif,
    FolderTree,
    TogglePanels,
    OpenParent,
    PrevFolder,
    GoToPage,
    GoToFirst,
    GoToLast,
    NextFolder,
    Next,
    Previous,
    Random,
    RandomPrev,
    RotateRight,
    RotateLeft,
    ComparePin,
    CompareToggle,
    PlayPause,
    FrameNext,
    FramePrev,
    ChapterPrev,
    ChapterNext,
    SpeedSlower,
    SpeedFaster,
    #[cfg(all(unix, not(target_os = "macos")))]
    DiscTitles,
    MuteLiveAudio,
    ToggleSubtitles,
    SubtitleCycle,
    AudioCycle,
    Documentation,
    Help,
    About,
}

/// The menu commands that [`App::dispatch_menu`] runs itself, not by way of the core's `CoreEvent::MenuAction`, which
/// asks Browse first. None of them may have a meaning of its own in Browse (the test below), or a menu command would go
/// past the list: File ▸ Delete deleted the photo on screen while a folder was selected in Browse (Armin, 2026-12-30).
pub fn shell_runs(action: MenuAction) -> bool {
    match action {
        // The photo's own menu, whose right-click gives the photo the keys first.
        MenuAction::CopyPdfText | MenuAction::CopyPageImage => true,
        MenuAction::SortSelected(_) | MenuAction::QuickSortSettings => true,
        MenuAction::NewFolder | MenuAction::PutChecked(_) | MenuAction::Browse => true,
        MenuAction::Selection(Action::BrowseGrid | Action::BrowseList) => true,
        MenuAction::BrowseSidebar | MenuAction::SelectChecked => true,
        MenuAction::ShowKind(_) | MenuAction::Text(_) => true,
        #[cfg(all(unix, not(target_os = "macos")))]
        MenuAction::DiscTitles => true,
        _ => false,
    }
}

impl MenuAction {
    /// Map a menu item to the central [`Action`] (task #8), so the menu dispatches
    /// through the same path as the keyboard. `Original` sets original mode (vs. the
    /// keyboard's `0`, which toggles); `Exit` is `Quit`.
    pub fn to_action(self) -> Action {
        match self {
            MenuAction::OpenFile => Action::OpenFile,
            MenuAction::OpenFolder => Action::OpenFolder,
            MenuAction::CancelScan => Action::CancelScan,
            MenuAction::SaveRotation => Action::SaveRotation,
            MenuAction::Export => Action::Export,
            MenuAction::RevealLastExport => Action::RevealLastExport,
            MenuAction::Reveal => Action::RevealInFileManager,
            MenuAction::Delete => Action::Delete,
            MenuAction::DeletePermanently => Action::DeletePermanent,
            MenuAction::Settings => Action::Settings,
            // `App::dispatch_menu` opens Settings on its Quick Sort tab itself.
            MenuAction::QuickSortSettings => Action::Settings,
            // The shell does it (`dispatch_menu`); this is only what it's nearest to.
            MenuAction::SelectChecked => Action::SelectAll,
            MenuAction::NewFolder
            | MenuAction::BrowseSidebar
            | MenuAction::ShowKind(_)
            | MenuAction::Text(_)
            | MenuAction::Browse
            | MenuAction::PutChecked(_) => Action::Refresh,
            MenuAction::Exit => Action::Quit,
            MenuAction::Undo => Action::Undo,
            MenuAction::Copy => Action::Copy,
            MenuAction::CopyPath => Action::CopyPath,
            MenuAction::CopyImageDetails => Action::CopyImageDetails,
            MenuAction::CopyImageText => Action::CopyImageText,
            // `App::dispatch_menu` runs these two itself; Copy is the nearest action.
            MenuAction::CopyPdfText | MenuAction::CopyPageImage => Action::Copy,
            MenuAction::CopyGenerationPrompt => Action::CopyGenerationPrompt,
            MenuAction::CopyGenerationData => Action::CopyGenerationData,
            MenuAction::QuickSort(i) => Action::QuickSort(i),
            MenuAction::Selection(action) => action,
            // `App::dispatch_menu` runs it itself. The nearest action is one that changes no file.
            MenuAction::SortSelected(_) => Action::ShowSelected,
            MenuAction::DescribeImage => Action::DescribeImage,
            MenuAction::AskImage => Action::AskImage,
            MenuAction::CopyDescription => Action::CopyDescription,
            MenuAction::Fit => Action::ScaleFit,
            MenuAction::Fill => Action::ScaleFill,
            MenuAction::Original => Action::ScaleOriginal,
            MenuAction::ZoomIn => Action::ZoomIn,
            MenuAction::ZoomOut => Action::ZoomOut,
            MenuAction::Fullscreen => Action::Fullscreen,
            MenuAction::Recursive => Action::Recursive,
            MenuAction::ShowArchives => Action::ShowArchives,
            MenuAction::ShowAudio => Action::ShowAudio,
            MenuAction::PlayFolder => Action::PlayFolder,
            MenuAction::ShowTranscript => Action::ShowTranscript,
            MenuAction::Refresh => Action::Refresh,
            MenuAction::Slideshow => Action::SlideshowToggle,
            MenuAction::SlideshowFaster => Action::SlideshowFaster,
            MenuAction::SlideshowSlower => Action::SlideshowSlower,
            MenuAction::ExportMode => Action::ExportMode,
            MenuAction::ToggleToolbar => Action::ToggleToolbar,
            MenuAction::Info => Action::Info,
            MenuAction::FullExif => Action::FullExif,
            MenuAction::FolderTree => Action::FolderTree,
            MenuAction::TogglePanels => Action::TogglePanels,
            MenuAction::OpenParent => Action::OpenParent,
            MenuAction::PrevFolder => Action::PrevFolder,
            MenuAction::GoToPage => Action::GoToPage,
            MenuAction::GoToFirst => Action::GoToFirst,
            MenuAction::GoToLast => Action::GoToLast,
            MenuAction::NextFolder => Action::NextFolder,
            MenuAction::Next => Action::Next,
            MenuAction::Previous => Action::Prev,
            MenuAction::Random => Action::Random,
            MenuAction::RandomPrev => Action::RandomPrev,
            MenuAction::RotateRight => Action::RotateCw,
            MenuAction::RotateLeft => Action::RotateCcw,
            MenuAction::ComparePin => Action::ComparePin,
            MenuAction::CompareToggle => Action::CompareToggle,
            MenuAction::PlayPause => Action::PlayPause,
            // The windowed Linux menu intercepts the chooser in dispatch_menu.
            #[cfg(all(unix, not(target_os = "macos")))]
            MenuAction::DiscTitles => Action::Thumbnails,
            MenuAction::FrameNext => Action::FrameNext,
            MenuAction::FramePrev => Action::FramePrev,
            MenuAction::ChapterPrev => Action::ChapterPrev,
            MenuAction::ChapterNext => Action::ChapterNext,
            MenuAction::SpeedSlower => Action::SpeedSlower,
            MenuAction::SpeedFaster => Action::SpeedFaster,
            MenuAction::MuteLiveAudio => Action::MuteLiveAudio,
            MenuAction::ToggleSubtitles => Action::ToggleSubtitles,
            MenuAction::SubtitleCycle => Action::SubtitleCycle,
            MenuAction::AudioCycle => Action::AudioNext,
            MenuAction::Documentation => Action::Documentation,
            MenuAction::Help => Action::Help,
            MenuAction::About => Action::About,
        }
    }
}

/// Map a clicked item's id to its [`MenuAction`]. `None` for an unknown id (so a
/// stray/foreign menu event is simply ignored). Pure — the seam the tests pin.
pub fn action_for(id: &str) -> Option<MenuAction> {
    use ids::*;
    let action = match id {
        OPEN_FILE => MenuAction::OpenFile,
        OPEN_FOLDER => MenuAction::OpenFolder,
        CANCEL_SCAN => MenuAction::CancelScan,
        SAVE_ROTATION => MenuAction::SaveRotation,
        EXPORT => MenuAction::Export,
        REVEAL_LAST_EXPORT => MenuAction::RevealLastExport,
        REVEAL => MenuAction::Reveal,
        DELETE => MenuAction::Delete,
        DELETE_PERMANENTLY => MenuAction::DeletePermanently,
        SETTINGS => MenuAction::Settings,
        QUICK_SORT_SETTINGS => MenuAction::QuickSortSettings,
        SELECT_CHECKED => MenuAction::SelectChecked,
        NEW_FOLDER => MenuAction::NewFolder,
        PUT_CHECKED_MOVE => MenuAction::PutChecked(true),
        PUT_CHECKED_COPY => MenuAction::PutChecked(false),
        BROWSE_SIDEBAR => MenuAction::BrowseSidebar,
        BROWSE => MenuAction::Browse,
        EXIT => MenuAction::Exit,
        UNDO => MenuAction::Undo,
        COPY => MenuAction::Copy,
        COPY_PATH => MenuAction::CopyPath,
        COPY_IMAGE_DETAILS => MenuAction::CopyImageDetails,
        COPY_IMAGE_TEXT => MenuAction::CopyImageText,
        COPY_PDF_TEXT => MenuAction::CopyPdfText,
        COPY_PAGE_IMAGE => MenuAction::CopyPageImage,
        COPY_GEN_PROMPT => MenuAction::CopyGenerationPrompt,
        COPY_GEN_DATA => MenuAction::CopyGenerationData,
        DESCRIBE => MenuAction::DescribeImage,
        ASK_IMAGE => MenuAction::AskImage,
        COPY_DESCRIPTION => MenuAction::CopyDescription,
        FIT => MenuAction::Fit,
        FILL => MenuAction::Fill,
        ORIGINAL => MenuAction::Original,
        ZOOM_IN => MenuAction::ZoomIn,
        ZOOM_OUT => MenuAction::ZoomOut,
        FULLSCREEN => MenuAction::Fullscreen,
        RECURSIVE => MenuAction::Recursive,
        SHOW_ARCHIVES => MenuAction::ShowArchives,
        SHOW_AUDIO => MenuAction::ShowAudio,
        PLAY_FOLDER => MenuAction::PlayFolder,
        TRANSCRIPT => MenuAction::ShowTranscript,
        REFRESH => MenuAction::Refresh,
        SLIDESHOW => MenuAction::Slideshow,
        SLIDESHOW_FASTER => MenuAction::SlideshowFaster,
        SLIDESHOW_SLOWER => MenuAction::SlideshowSlower,
        EXPORT_MODE => MenuAction::ExportMode,
        TOOLBAR => MenuAction::ToggleToolbar,
        INFO => MenuAction::Info,
        FULL_EXIF => MenuAction::FullExif,
        FOLDER_TREE => MenuAction::FolderTree,
        TOGGLE_PANELS => MenuAction::TogglePanels,
        OPEN_PARENT => MenuAction::OpenParent,
        PREV_FOLDER => MenuAction::PrevFolder,
        GO_TO_PAGE => MenuAction::GoToPage,
        GO_TO_FIRST => MenuAction::GoToFirst,
        GO_TO_LAST => MenuAction::GoToLast,
        NEXT_FOLDER => MenuAction::NextFolder,
        NEXT => MenuAction::Next,
        PREVIOUS => MenuAction::Previous,
        RANDOM => MenuAction::Random,
        RANDOM_PREV => MenuAction::RandomPrev,
        ROTATE_RIGHT => MenuAction::RotateRight,
        ROTATE_LEFT => MenuAction::RotateLeft,
        COMPARE_PIN => MenuAction::ComparePin,
        COMPARE_TOGGLE => MenuAction::CompareToggle,
        PLAY_PAUSE => MenuAction::PlayPause,
        FRAME_NEXT => MenuAction::FrameNext,
        FRAME_PREV => MenuAction::FramePrev,
        CHAPTER_PREV => MenuAction::ChapterPrev,
        CHAPTER_NEXT => MenuAction::ChapterNext,
        SPEED_SLOWER => MenuAction::SpeedSlower,
        SPEED_FASTER => MenuAction::SpeedFaster,
        MUTE_LIVE_AUDIO => MenuAction::MuteLiveAudio,
        TOGGLE_SUBTITLES => MenuAction::ToggleSubtitles,
        SUBTITLE_CYCLE => MenuAction::SubtitleCycle,
        AUDIO_CYCLE => MenuAction::AudioCycle,
        DOCUMENTATION => MenuAction::Documentation,
        HELP => MenuAction::Help,
        ABOUT => MenuAction::About,
        // Quick Sort slots (task #136) are sixteen ids that would be sixteen near-identical
        // arms here, so they resolve through the action vocabulary itself — the same
        // `quick_sort_N` ids the keymap file uses. A slot added to `SLOT_COUNT` therefore
        // needs no change in this file at all.
        other => match Action::from_id(other) {
            Some(Action::QuickSort(i)) => MenuAction::QuickSort(i),
            Some(
                a @ (Action::ToggleSelected
                | Action::ShowSelected
                | Action::SelectAll
                | Action::DeselectAll
                | Action::DeleteSelected
                | Action::DeleteTrashed
                | Action::RenameChecked
                | Action::Rename
                | Action::AdvancedRename
                | Action::BrowseGrid
                | Action::BrowseList
                | Action::GoToFolder
                | Action::ConnectToServer),
            ) => MenuAction::Selection(a),
            _ if text_menu::Command::from_id(other).is_some() => {
                MenuAction::Text(text_menu::Command::from_id(other)?)
            }
            _ => match other.strip_prefix(SHOW_KIND_PREFIX) {
                Some(kind) => {
                    let kind: usize = kind.parse().ok()?;
                    MenuAction::ShowKind(*Media::ALL.get(kind)?)
                }
                None => {
                    let slot = other.strip_prefix(SORT_SELECTED_PREFIX)?.parse().ok()?;
                    MenuAction::SortSelected(slot)
                }
            },
        },
    };
    Some(action)
}

/// The kinds of files in View ▸ Show (task #290), as far as they're switched on. Each one's item: archives and audio have an
/// action, which somebody can give a key. What Blaze can't show isn't in it.
pub fn shown_kinds() -> impl Iterator<Item = (Media, MenuAction)> {
    let on = |kind: &Media| match kind {
        Media::Audio => blaze_app_core::audio::enabled(),
        Media::Code => blaze_app_core::text_file::enabled(),
        Media::Other => false,
        _ => true,
    };
    Media::ALL.into_iter().filter(on).map(|kind| {
        let action = match kind {
            Media::Archive => MenuAction::ShowArchives,
            Media::Audio => MenuAction::ShowAudio,
            _ => MenuAction::ShowKind(kind),
        };
        (kind, action)
    })
}

/// A kind's words there, and whether it has a check mark. Code and data can go by the folder, which is neither on nor off. Neither
/// Windows' menus nor ours have a mark for that, as the Mac's do, so the words say it, with the word that Settings has.
pub fn kind_state(kind: Media, s: &crate::contract::MenuState) -> (String, bool) {
    let by_folder = kind == Media::Code && s.code_by_folder;
    let words = match by_folder {
        true => format!("{} (Automatic)", kind.words()),
        false => kind.words().into(),
    };
    (words, s.viewed.has(kind) && !by_folder)
}

/// A folder's name may hold an `&`, which a Windows menu would take for the next letter's
/// underline ("Beta & Co" showed as "Beta  Co" with the C underlined). muda passes it through.
pub fn mnemonic_safe(name: &str) -> String {
    name.replace('&', "&&")
}

/// One labelled item. The label may carry a shortcut hint after a tab (`"\t"`),
/// which Windows right-aligns in the accelerator column — a *hint only*, not a
/// registered accelerator (the winit key handler owns the keys).
fn item(id: &str, label: &str) -> MenuItem {
    // `None` accelerator: do NOT register a real muda accelerator, or it would
    // double-fire alongside our winit key handler.
    MenuItem::with_id(id, label, true, None)
}

/// A checkable item (View menu: scale mode, recursive, fullscreen). Same "label may
/// carry a `\t` hint, no real accelerator" rule as [`item`]. Starts unchecked; the
/// app pushes the live state via [`ViewChecks`] right after the menu attaches, so the
/// initial value here doesn't matter.
// The native menu is Windows/macOS-only (muda needs the off-by-default `gtk` feature on Linux),
// so this — and `BuiltMenu`/`build_menu` below — are dead on Linux; allow it only there.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn check_item(id: &str, label: &str) -> CheckMenuItem {
    CheckMenuItem::with_id(id, label, true, false, None)
}

/// The user's **current** shortcut for `action` as a display string (e.g. `"Space"`,
/// `"Shift+R"`, `"P"`), or empty if the action is unbound. Sourced live from the keymap so
/// the menu reflects **customized** bindings (`KeyChord`'s `Display` — the same text the
/// Settings ▸ Shortcuts editor shows), never a hardcoded guess. The first binding wins when
/// an action has two (menus show one accelerator). Used by the Windows native menu (the Linux
/// egui menu renders labels without the `\t` accelerator hint); kept + tested cross-platform.
///
/// Context-aware (task #142): over a live video (`space_toggles_video`) Next shows Skip
/// Next's key and Play/Pause shows Next's, because that's what those keys do then. The
/// rule lives in the core ([`Keymap::menu_hint`]) so every shell's menu says the same thing.
fn shortcut_hint(keymap: &Keymap, action: Action, space_toggles_video: bool) -> String {
    keymap
        .menu_hint(action, space_toggles_video)
        .map(|c| c.in_a_menu(c.word_label()))
        .unwrap_or_default()
}

/// Check's shortcut, for the row menus: the one that works in Browse's list as well (task #384).
pub fn check_hint(keymap: &Keymap) -> String {
    shortcut_hint(keymap, Action::ToggleSelected, false)
}

/// A menu label with the action's current shortcut appended as a `\t` hint
/// (`"Next\tSpace"`), which **Windows** right-aligns in the accelerator column. Sourced
/// live from the keymap so it tracks customized bindings. No hint if the action is unbound,
/// so an un-shortcutted item just reads as its plain label. Used by the Windows native menu;
/// the Linux egui menu builds its rows from the plain labels + the model, not this `\t` form.
pub(crate) fn labeled(keymap: &Keymap, base: &str, action: Action) -> String {
    LABELED.with(|l| l.borrow_mut().as_mut().map(|l| l.push(action)));
    labeled_in(keymap, base, action, false)
}

/// [`labeled`] for the current context — see [`shortcut_hint`] (task #142).
fn labeled_in(keymap: &Keymap, base: &str, action: Action, space_toggles_video: bool) -> String {
    let hint = shortcut_hint(keymap, action, space_toggles_video);
    if hint.is_empty() {
        base.to_string()
    } else {
        format!("{base}\t{hint}")
    }
}

/// Labels of the items whose hint changes with context, shared by the native bar, its
/// runtime refresh ([`ContextHints::refresh`]) and the egui bar so the three can't drift.
const NEXT_LABEL: &str = "Next";
const PLAY_PAUSE_LABEL: &str = "Play/Pause";

/// The native menu items whose shortcut hint depends on context (task #142). Over a live
/// video Space pauses and ⇧Space moves on, so Image ▸ Next and Playback ▸ Play/Pause swap
/// hints. muda labels are set once at build, so the app holds these and re-labels them
/// whenever `MenuState::space_toggles_video` flips (`App::apply_menu_to_native`).
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub struct ContextHints {
    next: MenuItem,
    play_pause: MenuItem,
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
impl ContextHints {
    /// Re-label both items for the current context and keymap.
    pub fn refresh(&self, keymap: &Keymap, space_toggles_video: bool) {
        self.next.set_text(labeled_in(
            keymap,
            NEXT_LABEL,
            Action::Next,
            space_toggles_video,
        ));
        self.play_pause.set_text(labeled_in(
            keymap,
            PLAY_PAUSE_LABEL,
            Action::PlayPause,
            space_toggles_video,
        ));
    }
}

/// Handles to the View-menu checkable items, returned from [`build_menu`] so the app
/// can mirror its live state onto them (see `App::refresh_view_menu_checks`). Scale
/// mode is a one-of-three group (exactly one checked); `recursive`/`fullscreen` are
/// independent toggles.
pub struct ViewChecks {
    pub fit: CheckMenuItem,
    pub fill: CheckMenuItem,
    pub original: CheckMenuItem,
    pub recursive: CheckMenuItem,
    /// View ▸ Show: the kinds of files that the viewer stops on (task #290).
    pub shown: Vec<(Media, CheckMenuItem)>,
    /// Playback ▸ Play Folder (task #179), likewise.
    pub play_folder: Option<CheckMenuItem>,
    pub fullscreen: CheckMenuItem,
    pub slideshow: CheckMenuItem,
    /// View ▸ Show Toolbar (#61): checked while the docked windowed toolbar is on.
    pub toolbar: CheckMenuItem,
    /// The two info overlays are mutually exclusive toggles (basic vs. full EXIF);
    /// exactly one — or neither — is checked, mirroring `App::info`.
    pub info: CheckMenuItem,
    pub full_exif: CheckMenuItem,
    /// View ▸ Hide Panels (task #54): checked while rich panels are Tab-hidden;
    /// enabled only with a panel open (mirrors the core's `hide_panels_enabled`).
    pub toggle_panels: CheckMenuItem,
    /// Checked when Live Photo audio is muted (#38), mirroring `settings.mute_live_audio`.
    pub mute_live_audio: CheckMenuItem,
    /// View ▸ Subtitles (task #90): checked when captions are on, mirroring
    /// `settings.subtitles`. Always *enabled*, like Mute — a preference
    /// you set whenever you like, not a property of what's on screen.
    pub subtitles: CheckMenuItem,
    /// View ▸ Export Mode (task #89): checked while the mode is on.
    pub export_mode: CheckMenuItem,
    /// View ▸ Slideshow Faster / Slower: plain items, retitled in Export mode, where `[` /
    /// `]` step the quality (`MenuState::step_keys`).
    pub step_down: MenuItem,
    pub step_up: MenuItem,
}

/// Everything [`build_menu`] hands back: the menu itself plus the item handles whose
/// state the app toggles at runtime (Save Rotation's enabled flag; the View checks).
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub struct BuiltMenu {
    pub menu: Menu,
    pub save_rotation: MenuItem,
    /// File ▸ Export… (task #89) — enters Export mode, or exports in it
    /// (`AppCore::export_menu_enabled`).
    pub export: MenuItem,
    /// File ▸ Show Last Export in File Explorer (task #89) — enabled once something was
    /// exported this session.
    pub reveal_last_export: MenuItem,
    /// File ▸ Show in File Explorer. Enabled for individual files and Blu-ray features.
    pub reveal: MenuItem,
    pub go_to_page: MenuItem,
    /// File ▸ Stop Scanning. Returned so the app can enable it only while a folder scan is
    /// streaming in (see `App::refresh_cancel_scan_menu_item`). Starts disabled.
    pub cancel_scan: MenuItem,
    /// The Edit ▸ Undo item. Returned so the app can flip its enabled state + title
    /// ("Undo" → "Undo Save Rotation") to mirror the top of the undo stack (see
    /// `App::refresh_undo_menu_item`). Starts disabled (nothing to undo at launch).
    pub undo: MenuItem,
    /// Image ▸ Pin for Compare (task #43). Checkable — checked while the displayed
    /// photo IS the pin; enabled only with a photo on screen. Starts disabled.
    pub compare_pin: CheckMenuItem,
    /// Image ▸ Compare with Pinned — the `Y` flip. Enabled once a pin exists.
    /// Starts disabled.
    pub compare_toggle: MenuItem,
    /// The Playback ▸ Subtitle Track flyout (task #99). Held because its rows are **per
    /// file**, so unlike everything else here they are rebuilt at runtime rather than
    /// checked/enabled — see `App::refresh_subtitle_track_menu`. Starts empty.
    ///
    /// ⚠ **Never disable the holder** to say "no video". macOS learned this the hard way: a
    /// disabled submenu item can't be hovered, so its delegate never fires again and nothing
    /// can re-enable it — greying it out once greyed it out *permanently*. muda rebuilds
    /// rather than pulls, so it isn't literally the same trap, but the rule that saves us is
    /// the same one: the state lives in the submenu's **contents** ("No Video"), which are
    /// always re-derivable, never in the holder's enabled flag.
    pub subtitle_tracks: Submenu,
    /// The File ▸ Quick Sort flyout (task #136). Held for the same reason as
    /// [`subtitle_tracks`](BuiltMenu::subtitle_tracks): its rows are the user's configured
    /// slots, so they are **refilled** at runtime (`App::refresh_quick_sort_menu`) rather
    /// than checked/enabled. The same never-disable-the-holder rule applies — "No Folders
    /// Configured" lives in the contents, never in the holder's enabled flag.
    pub quick_sort: Submenu,
    pub selection: SelectionItems,
    /// The Playback ▸ Audio Track flyout (task #99) — same rebuilt-per-file contract
    /// (and the same ⚠ never-disable-the-holder rule) as `subtitle_tracks`.
    pub audio_tracks: Submenu,
    pub text: TextItems,
    pub speeds: SpeedMenu,
    pub chapters: Submenu,
    pub titles: Submenu,
    pub checks: ViewChecks,
    /// Image ▸ Next and Playback ▸ Play/Pause, re-labelled when a video starts or stops
    /// owning Space (task #142).
    pub context_hints: ContextHints,
    /// Every item labelled from the keymap, re-labelled when a key changes in Settings.
    pub key_hints: KeyHints,
}

/// The native items whose shortcut hint is a keymap label. muda labels are set once at build, so
/// without this a key changed in Settings worked at once but the menu showed the old one until
/// the next start. Image ▸ Next and Playback ▸ Play/Pause are [`ContextHints`]' own, and an item
/// with a hint of its own (`Exit\tEsc`) is left alone.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub struct KeyHints(Vec<(muda::MenuItemKind, Action)>);

thread_local! {
    /// While [`build_menu`] runs: the actions [`labeled`] gave a keymap label.
    static LABELED: std::cell::RefCell<Option<Vec<Action>>> = const { std::cell::RefCell::new(None) };
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
impl KeyHints {
    /// The items in `items` for `labeled`'s actions, found by their ids.
    fn collect(
        items: &[muda::MenuItemKind],
        labeled: &[Action],
        found: &mut Vec<(muda::MenuItemKind, Action)>,
    ) {
        for it in items {
            if let Some(sub) = it.as_submenu() {
                Self::collect(&sub.items(), labeled, found);
                continue;
            }
            let id = match (it.as_menuitem(), it.as_check_menuitem()) {
                (Some(m), _) => m.id().as_ref().to_string(),
                (_, Some(c)) => c.id().as_ref().to_string(),
                _ => continue,
            };
            if id == ids::NEXT || id == ids::PLAY_PAUSE {
                continue;
            }
            let action = action_for(&id)
                .map(MenuAction::to_action)
                .filter(|a| a.id() == id);
            if let Some(action) = action.filter(|a| labeled.contains(a)) {
                found.push((it.clone(), action));
            }
        }
    }

    /// What each item should read for `keymap`, by id, keeping the words it shows now (Select or
    /// Deselect). muda's `text()` leaves out the hint.
    fn labels(&self, keymap: &Keymap) -> Vec<(String, String)> {
        let label = |id: &muda::MenuId, text: String, action: Action| {
            let base = text.split('\t').next().unwrap_or_default().to_string();
            (id.as_ref().to_string(), labeled(keymap, &base, action))
        };
        let each = self.0.iter().filter_map(|(it, action)| {
            match (it.as_menuitem(), it.as_check_menuitem()) {
                (Some(m), _) => Some(label(m.id(), m.text(), *action)),
                (_, Some(c)) => Some(label(c.id(), c.text(), *action)),
                _ => None,
            }
        });
        each.collect()
    }

    /// Re-label them for `keymap`.
    pub fn refresh(&self, keymap: &Keymap) {
        for ((it, _), (_, text)) in self.0.iter().zip(self.labels(keymap)) {
            if let Some(m) = it.as_menuitem() {
                m.set_text(text);
            } else if let Some(c) = it.as_check_menuitem() {
                c.set_text(text);
            }
        }
    }
}

/// Build the full menu bar. Best-effort: a failed `append` (rare) is logged and the
/// rest of the menu still builds, so the app never fails to start over a menu glitch.
///
/// Returns the menu plus the item handles `main.rs` toggles at runtime: the **Save
/// Rotation** item (enabled only when the current photo has an unsaved rotation on an
/// EXIF-writable file — see `App::refresh_save_menu_item`; starts disabled), and the
/// **View checks** (scale mode / recursive / fullscreen — see
/// `App::refresh_view_menu_checks`).
/// Fill a **Quick Sort flyout** with the configured slots (task #136).
///
/// Shared by the menu bar and the right-click menu so the two can't drift — and built from
/// `blaze_app_core::quick_sort::menu_rows`, so the row wording is the core's, not this file's.
///
/// Always ends with **Configure Slots…**, even when every slot is set: it is how the feature
/// is discovered at all, and a mouse user is exactly who needs the route to Settings. With
/// nothing configured that footer is the only live row, under a disabled explanation — an
/// empty menu would read as broken.
pub fn fill_quick_sort(
    sub: &Submenu,
    slots: &[blaze_app_core::quick_sort::QuickSortSlot],
    keymap: &Keymap,
) {
    // muda has no `remove_all`, and `remove_at` shifts the rest down — so drain from 0.
    while sub.remove_at(0).is_some() {}
    let rows = blaze_app_core::quick_sort::menu_rows(slots, |slot| {
        keymap
            .slot(Action::QuickSort(slot), 0)
            .map(|c| c.to_string())
    });
    if rows.is_empty() {
        let none = MenuItem::with_id("quick_sort_none", "No Folders Configured", false, None);
        let _ = sub.append(&none);
    }
    for row in &rows {
        // The chord rides in muda's accelerator column via the same `\t` convention the
        // rest of this file uses; an unbound slot simply shows no hint.
        let title = mnemonic_safe(&row.title);
        let label = if row.chord.is_empty() {
            title
        } else {
            format!("{title}\t{}", row.chord)
        };
        let _ = sub.append(&item(row.action.id(), &label));
    }
    let _ = sub.append(&PredefinedMenuItem::separator());
    let _ = sub.append(&item(ids::QUICK_SORT_SETTINGS, "Configure Slots\u{2026}"));
}

/// What goes by the text on the screen.
#[derive(Clone)]
pub struct TextItems {
    /// View > Text.
    sub: Submenu,
    /// Image > Rotate Right and Rotate Left. A text has neither.
    rotate: [MenuItem; 2],
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
impl TextItems {
    /// `None`: the file on the screen isn't a text.
    pub fn show(&self, text: Option<&text_menu::State>, source_keys: &str) {
        let photo = text_menu::is_photo(text);
        self.rotate.iter().for_each(|i| i.set_enabled(photo));
        let sub = &self.sub;
        while sub.remove_at(0).is_some() {}
        match text {
            Some(text) => append_text(&text.rows(true, source_keys), |row| _ = sub.append(row)),
            None => {
                let none = MenuItem::with_id("text_none", "No Text File", false, None);
                let _ = sub.append(&none);
            }
        }
    }
}

/// A text's commands as Windows' menu items.
fn append_text(rows: &[text_menu::Row], mut append: impl FnMut(&dyn muda::IsMenuItem)) {
    let one = |i: &text_menu::Item, append: &mut dyn FnMut(&dyn muda::IsMenuItem)| {
        let (id, label) = (i.command.id(), mnemonic_safe(&i.label));
        match i.on {
            Some(on) => append(&CheckMenuItem::with_id(id, label, i.enabled, on, None)),
            None => append(&MenuItem::with_id(id, label, i.enabled, None)),
        }
    };
    for row in rows {
        match row {
            text_menu::Row::Item(i) => one(i, &mut append),
            text_menu::Row::Line => append(&PredefinedMenuItem::separator()),
            text_menu::Row::Encodings(all) => {
                let sub = Submenu::new("Text Encoding", true);
                for (n, i) in all.iter().enumerate() {
                    if n == 1 {
                        let _ = sub.append(&PredefinedMenuItem::separator());
                    }
                    one(i, &mut |item| _ = sub.append(item));
                }
                append(&sub);
            }
        }
    }
}

/// Fill File ▸ Move Selected To: the same folders, for everything that's selected (task #259).
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub fn fill_sort_selected(
    sub: &Submenu,
    slots: &[blaze_app_core::quick_sort::QuickSortSlot],
    files: bool,
) {
    // "Copy Selected To" when every slot that's set copies.
    sub.set_text(blaze_app_core::quick_sort::selection_verb(slots).selection_menu());
    while sub.remove_at(0).is_some() {}
    let rows = blaze_app_core::quick_sort::menu_rows(slots, |_| None);
    if rows.is_empty() {
        let none = MenuItem::with_id("sort_selected_none", "No Folders Configured", false, None);
        let _ = sub.append(&none);
    }
    for row in &rows {
        if let Action::QuickSort(slot) = row.action {
            let id = format!("{}{slot}", ids::SORT_SELECTED_PREFIX);
            let _ = sub.append(&item(&id, &mnemonic_safe(&row.title)));
        }
    }
    let _ = sub.append(&PredefinedMenuItem::separator());
    let _ = sub.append(&item(ids::QUICK_SORT_SETTINGS, "Configure Slots\u{2026}"));
    enable_sort_selected(sub, files);
}

/// Grey out File ▸ Move Selected To's folders while nothing that's selected can move (`files`,
/// as for Delete Selected). Configure Slots… stays: it's how a folder gets set up.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
pub fn enable_sort_selected(sub: &Submenu, files: bool) {
    for it in sub.items() {
        if let Some(it) = it.as_menuitem() {
            if it.id().as_ref().starts_with(ids::SORT_SELECTED_PREFIX) {
                it.set_enabled(files);
            }
        }
    }
}

/// The items for the selection (task #259), kept for their labels and states.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
/// What Move and Copy Checked Files say while there's nothing for them to do (task #396).
const PUT_WORDS: [&str; 2] = ["Move Checked Files Here", "Copy Checked Files Here"];

/// The words of Move and Copy Checked Files: the core's, or [`PUT_WORDS`].
pub fn put_words(put: &Option<[String; 2]>) -> [String; 2] {
    put.clone().unwrap_or(PUT_WORDS.map(String::from))
}

pub struct SelectionItems {
    /// File ▸ Rename and Advanced Rename, and the File menu they're in, as Advanced Rename comes and goes.
    rename: MenuItem,
    advanced: MenuItem,
    advanced_in: std::cell::Cell<bool>,
    file: std::cell::RefCell<Option<Submenu>>,
    toggle: MenuItem,
    show: CheckMenuItem,
    all: MenuItem,
    /// Select Checked Files, while Browse has the keys.
    checked: MenuItem,
    /// File ▸ New Folder, while Browse is on screen.
    pub new_folder: MenuItem,
    /// View ▸ Show Sidebar, while Browse is on screen; checked while its sidebar is.
    pub sidebar: CheckMenuItem,
    /// View ▸ Browse, checked while it's open.
    pub browse: CheckMenuItem,
    /// View ▸ Browse as Grid and Browse as List, the one shown checked.
    pub browse_grid: CheckMenuItem,
    pub browse_list: CheckMenuItem,
    deselect: MenuItem,
    /// File ▸ Rename 12 Checked Files…, Delete, Move 12 Checked Files to Recycle Bin… and Delete Permanently, in the core's
    /// words (task #414).
    rename_checked: MenuItem,
    trash: MenuItem,
    delete: MenuItem,
    delete_now: MenuItem,
    /// File ▸ Move Selected To.
    pub sort: Submenu,
    /// How many files are checked, as the menu's state last said.
    checked_count: std::cell::Cell<usize>,
    /// File ▸ Move and Copy Checked Files Here, below it (task #396).
    put_move: MenuItem,
    put_copy: MenuItem,
    /// File ▸ Permanently Delete Trashed Items, below Delete Permanently, where Blaze can do it (task #412); grey with
    /// nothing to delete. What it last said.
    trashed: MenuItem,
    trashed_shown: std::cell::RefCell<Option<Option<String>>>,
}

/// What File ▸ Permanently Delete Trashed Items says while there's nothing to delete.
const TRASHED_WORDS: &str = "Permanently Delete Trashed Items\u{2026}";

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
impl SelectionItems {
    fn new(keymap: &Keymap) -> Self {
        let new = |action: Action, label| {
            MenuItem::with_id(action.id(), labeled(keymap, label, action), false, None)
        };
        let show = Action::ShowSelected;
        Self {
            rename: new(Action::Rename, "Rename\u{2026}"),
            advanced: new(Action::AdvancedRename, "Advanced Rename\u{2026}"),
            advanced_in: std::cell::Cell::new(true),
            file: std::cell::RefCell::new(None),
            toggle: new(Action::ToggleSelected, "Check"),
            show: check_item(show.id(), &labeled(keymap, "Show Checked", show)),
            all: new(Action::SelectAll, all_label(false)),
            checked: MenuItem::with_id(ids::SELECT_CHECKED, "Select Checked Files", false, None),
            new_folder: MenuItem::with_id(ids::NEW_FOLDER, "New Folder\tCtrl+Shift+N", false, None),
            sidebar: CheckMenuItem::with_id(ids::BROWSE_SIDEBAR, "Show Sidebar", false, true, None),
            browse: CheckMenuItem::with_id(
                ids::BROWSE,
                labeled(keymap, "Browse", Action::Browse),
                true,
                false,
                None,
            ),
            browse_grid: check_item(
                Action::BrowseGrid.id(),
                &labeled(keymap, "Browse as Grid", Action::BrowseGrid),
            ),
            browse_list: check_item(
                Action::BrowseList.id(),
                &labeled(keymap, "Browse as List", Action::BrowseList),
            ),
            deselect: new(Action::DeselectAll, "Uncheck All"),
            rename_checked: new(Action::RenameChecked, "Rename Checked Files\u{2026}"),
            trash: MenuItem::with_id(
                ids::DELETE,
                labeled(keymap, "Delete", Action::Delete),
                true,
                None,
            ),
            delete: new(Action::DeleteSelected, "Move Checked Files to Recycle Bin"),
            delete_now: MenuItem::with_id(
                ids::DELETE_PERMANENTLY,
                labeled(keymap, "Delete Permanently", Action::DeletePermanent),
                true,
                None,
            ),
            sort: Submenu::new("Move Checked To", true),
            checked_count: std::cell::Cell::new(0),
            put_move: MenuItem::with_id(ids::PUT_CHECKED_MOVE, PUT_WORDS[0], false, None),
            put_copy: MenuItem::with_id(ids::PUT_CHECKED_COPY, PUT_WORDS[1], false, None),
            trashed: MenuItem::with_id(Action::DeleteTrashed.id(), TRASHED_WORDS, false, None),
            trashed_shown: std::cell::RefCell::new(None),
        }
    }

    /// Move and Copy Checked Files as the core calls them now, or grey (`None`).
    pub fn set_put(&self, put: &Option<[String; 2]>) {
        let words = put_words(put).map(|w| mnemonic_safe(&w));
        self.put_move.set_text(&words[0]);
        self.put_copy.set_text(&words[1]);
        self.put_move.set_enabled(put.is_some());
        self.put_copy.set_enabled(put.is_some());
    }

    pub fn refresh(&self, keymap: &Keymap, s: &crate::contract::MenuState) {
        self.browse
            .set_text(labeled(keymap, "Browse", Action::Browse));
        self.browse_grid
            .set_text(labeled(keymap, "Browse as Grid", Action::BrowseGrid));
        self.browse_list
            .set_text(labeled(keymap, "Browse as List", Action::BrowseList));
        self.show.set_checked(s.selection.only);
        self.all.set_enabled(s.compare_pin_enabled);
        self.checked_count.set(s.selection.count);
        enable_sort_selected(&self.sort, s.selection.files);
        // How many there are and how large, as the core says it; grey when there's nothing. No key.
        if self.trashed_shown.borrow().as_ref() != Some(&s.trashed) {
            let words = s
                .trashed
                .as_deref()
                .map_or(TRASHED_WORDS.into(), mnemonic_safe);
            self.trashed.set_text(words);
            self.trashed.set_enabled(s.trashed.is_some());
            *self.trashed_shown.borrow_mut() = Some(s.trashed.clone());
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))] // as with `build_menu`
impl SelectionItems {
    /// Edit ▸ Check All, or Select All while Browse or a text field has the keys.
    pub fn set_all_label(&self, keymap: &Keymap, rows_or_text: bool) {
        self.all
            .set_text(labeled(keymap, all_label(rows_or_text), Action::SelectAll));
    }

    /// The File menu's commands that change files, as the core says them now (task #414): each one's words and whether it can
    /// be chosen, with its key as the keymap has it. Advanced Rename isn't there with several rows.
    pub fn set_file_commands(&self, keymap: &Keymap, c: &FileCommands) {
        let set = |item: &MenuItem, command: &FileCommand, action: Action| {
            if !command.title.is_empty() {
                item.set_text(labeled(keymap, &mnemonic_safe(&command.title), action));
            }
            item.set_enabled(command.enabled);
        };
        set(&self.rename, &c.rename, Action::Rename);
        set(&self.advanced, &c.advanced_rename, Action::AdvancedRename);
        set(
            &self.rename_checked,
            &c.rename_checked,
            Action::RenameChecked,
        );
        set(&self.trash, &c.trash, Action::Delete);
        set(&self.delete, &c.trash_checked, Action::DeleteSelected);
        set(&self.delete_now, &c.delete, Action::DeletePermanent);
        // Edit ▸ Deselect All (the blue rows) or Uncheck All, which also says when it reaches files elsewhere.
        set(&self.deselect, &c.none, Action::DeselectAll);
        // Edit ▸ Check or Uncheck, the photo or the files among the blue rows ("Check 8 Files"), grey without a file.
        set(&self.toggle, &c.check, Action::ToggleSelected);
        let wanted = !c.advanced_rename.title.is_empty();
        if wanted == self.advanced_in.get() {
            return;
        }
        if let Some(file) = self.file.borrow().as_ref() {
            if wanted {
                let at = file.items().iter().position(|i| i.id() == self.rename.id());
                if let Some(at) = at {
                    let _ = file.insert(&self.advanced, at + 1);
                }
            } else {
                let _ = file.remove(&self.advanced);
            }
            self.advanced_in.set(wanted);
        }
    }

    /// Select Checked Files is there to be chosen while Browse has the keys (task #361).
    pub fn browse_has_keys(&self, keys: bool) {
        self.checked.set_enabled(keys);
    }

    /// Browse as Grid or as List checked, while Browse is on screen that way.
    pub fn browse_layout(&self, shown: Option<blaze_app_core::browse::Layout>) {
        use blaze_app_core::browse::Layout;
        self.browse_grid.set_checked(shown == Some(Layout::Grid));
        self.browse_list.set_checked(shown == Some(Layout::List));
    }

    /// New Folder and Show Sidebar go with Browse on screen (tasks #360, #260).
    pub fn browse_shown(&self, on_screen: bool, sidebar: bool) {
        self.browse.set_checked(on_screen);
        self.new_folder.set_enabled(on_screen);
        self.sidebar.set_enabled(on_screen);
        self.sidebar.set_checked(sidebar);
    }
}

/// Edit ▸ Select All by its other name: by the photo it checks them all; while Browse or a text field has the keys it
/// selects rows or text (the owner, 2026-12-30). The keymap's name for it stays.
pub fn all_label(rows_or_text: bool) -> &'static str {
    if rows_or_text {
        "Select All"
    } else {
        "Check All"
    }
}

fn select_label(selected: bool) -> &'static str {
    if selected {
        "Uncheck"
    } else {
        "Check"
    }
}

#[cfg_attr(not(windows), allow(dead_code))] // used on Windows; Linux has no native menu
pub fn build_menu(keymap: &Keymap) -> BuiltMenu {
    LABELED.with(|l| *l.borrow_mut() = Some(Vec::new()));
    let menu = Menu::new();
    let sep = || PredefinedMenuItem::separator();

    // Disabled until a rotation is pending on an eligible file (toggled at runtime).
    let save_rotation = MenuItem::with_id(ids::SAVE_ROTATION, "Save Rotation\tCtrl+S", false, None);
    // Disabled until an item is displayed (toggled at runtime, task #89). Enters Export
    // mode (`E` toggles it); in the mode, exports.
    // Ctrl+Enter exports where the panel is open, and only there.
    let export = labeled(keymap, "Export…", Action::ExportMode);
    let export = MenuItem::with_id(ids::EXPORT, export, false, None);
    // Disabled until something was exported this session (toggled at runtime).
    let reveal_last_export =
        MenuItem::with_id(ids::REVEAL_LAST_EXPORT, SHOW_EXPORT_IN_FILES, false, None);
    // Disabled until a real on-disk file is displayed (toggled at runtime).
    let reveal = MenuItem::with_id(ids::REVEAL, SHOW_IN_FILES, false, None);
    // Disabled until a folder scan is actually streaming in (toggled at runtime).
    let cancel_scan = MenuItem::with_id(ids::CANCEL_SCAN, "Stop Scanning", false, None);

    // Quick Sort (task #136), beside the other file operations. Populated by
    // `fill_quick_sort` here and refilled whenever the slots change — muda has no
    // `menuNeedsUpdate`, so a flyout built once would show yesterday's folders.
    let quick_sort = Submenu::new("Quick Sort", true);
    let selection = SelectionItems::new(keymap);
    let file = Submenu::new("&File", true);
    *selection.file.borrow_mut() = Some(file.clone());

    let _ = file.append_items(&[
        &item(
            ids::OPEN_FILE,
            &labeled(keymap, "Open File…", Action::OpenFile),
        ),
        &item(
            ids::OPEN_FOLDER,
            &labeled(keymap, "Open Folder…", Action::OpenFolder),
        ),
        &cancel_scan,
        &sep(),
        &save_rotation,
        &export,
        &reveal_last_export,
        &reveal,
        &quick_sort,
        &selection.sort,
        &selection.put_move,
        &selection.put_copy,
        &sep(),
        // As on the Mac (task #414): the commands about the photo or the selected rows, each followed by the one that names
        // the checked files.
        &selection.rename,
        &selection.advanced,
        &selection.rename_checked,
        &selection.trash,
        &selection.delete,
        &selection.delete_now,
        &sep(),
        &item(ids::SETTINGS, "Settings…\tCtrl+,"),
        &sep(),
        &item(ids::EXIT, "Exit\tEsc"),
    ]);
    // Below Delete Permanently, only where Blaze can be sure that each entry it deletes from the Recycle Bin is its own
    // (task #412).
    if blaze_app_core::delete::deletes_from_trash() {
        let at = file
            .items()
            .iter()
            .position(|i| i.id() == ids::DELETE_PERMANENTLY);
        if let Some(at) = at {
            let _ = file.insert(&selection.trashed, at + 1);
        }
    }

    // Edit: undo (top, the convention) + clipboard ops (Windows convention — Copy lives
    // under Edit, not File). Undo starts disabled; the app toggles its label + enabled
    // state to mirror the undo stack (see `App::refresh_undo_menu_item`).
    let undo = MenuItem::with_id(ids::UNDO, "Undo\tCtrl+Z", false, None);
    let edit = Submenu::new("&Edit", true);
    let _ = edit.append_items(&[
        &undo,
        &sep(),
        &selection.toggle,
        &selection.show,
        &selection.all,
        &selection.checked,
        &selection.deselect,
        &sep(),
        &item(ids::COPY, "Copy\tCtrl+C"),
        &item(ids::COPY_PATH, "Copy File Path\tShift+Ctrl+C"),
        // On-device OCR + QR payloads (task #45). Unbound by default; the hint
        // column picks up a user binding via the live keymap.
        &item(
            ids::COPY_IMAGE_TEXT,
            &labeled(keymap, "Copy Text from Image", Action::CopyImageText),
        ),
        // AI generation metadata (task #137). Always present rather than shown
        // only for generated images: muda has no `menuNeedsUpdate`, so a
        // per-photo rebuild costs a menu teardown on every navigation. The
        // commands toast honestly on an ordinary photo instead.
        &item(
            ids::COPY_GEN_PROMPT,
            &labeled(
                keymap,
                "Copy Generation Prompt",
                Action::CopyGenerationPrompt,
            ),
        ),
        &item(
            ids::COPY_GEN_DATA,
            &labeled(keymap, "Copy Generation Data", Action::CopyGenerationData),
        ),
        // AI image description (task #44).
        &PredefinedMenuItem::separator(),
        &item(
            ids::DESCRIBE,
            &labeled(keymap, "Describe Image or Text", Action::DescribeImage),
        ),
        &item(
            ids::ASK_IMAGE,
            &labeled(keymap, "Ask About Image…", Action::AskImage),
        ),
        &item(
            ids::COPY_DESCRIPTION,
            &labeled(keymap, "Copy AI Description", Action::CopyDescription),
        ),
    ]);

    // Scale mode is a one-of-three group; recursive/fullscreen are toggles. All five
    // are checkable so the View menu shows the current state (handles returned below).
    let fit = check_item(ids::FIT, &labeled(keymap, "Fit", Action::ScaleFit));
    let fill = check_item(
        ids::FILL,
        &labeled(keymap, "Crop to Fill", Action::ScaleFill),
    );
    let original = check_item(
        ids::ORIGINAL,
        &labeled(keymap, "Original 1:1", Action::ScaleOriginal),
    );
    let recursive = check_item(
        ids::RECURSIVE,
        &labeled(keymap, "Recursive (This Folder)", Action::Recursive),
    );
    // View ▸ Show: the kinds of files that the viewer stops on (task #290).
    let show = Submenu::new("Show", true);
    let shown: Vec<_> = shown_kinds()
        .map(|(kind, action)| {
            let words = mnemonic_safe(kind.words());
            let item = match action {
                MenuAction::ShowKind(_) => {
                    let number = kind as usize;
                    check_item(&format!("{}{number}", ids::SHOW_KIND_PREFIX), &words)
                }
                _ => {
                    let action = action.to_action();
                    check_item(action.id(), &labeled(keymap, &words, action))
                }
            };
            let _ = show.append(&item);
            (kind, item)
        })
        .collect();
    // Derive the hint from the keymap (F is the primary now, cross-platform), not a hardcoded
    // F11 — so the menu, the help overlay, and the toolbar's exit toast all advertise one key.
    let fullscreen = check_item(
        ids::FULLSCREEN,
        &labeled(keymap, "Quick Full Screen", Action::Fullscreen),
    );
    let slideshow = check_item(ids::SLIDESHOW, "Slideshow\tS");
    // The docked windowed toolbar (#61) — unbound by default, so no shortcut hint.
    let toolbar = check_item(ids::TOOLBAR, "Show Toolbar");
    let info = check_item(ids::INFO, &labeled(keymap, "Show Image Info", Action::Info));
    let full_exif = check_item(
        ids::FULL_EXIF,
        &labeled(keymap, "Show Detailed Info", Action::FullExif),
    );
    let toggle_panels = check_item(ids::TOGGLE_PANELS, "Hide Panels\tTab");
    let mute_live_audio = check_item(ids::MUTE_LIVE_AUDIO, "Mute\tM");
    let subtitles = check_item(ids::TOGGLE_SUBTITLES, "Subtitles\tC");
    let export_mode = check_item(
        ids::EXPORT_MODE,
        &labeled(keymap, "Export Mode", Action::ExportMode),
    );
    let step_down = item(ids::SLIDESHOW_FASTER, "Slideshow Faster\t[");
    let step_up = item(ids::SLIDESHOW_SLOWER, "Slideshow Slower\t]");

    let text = Submenu::new("Text", true);
    let view = Submenu::new("&View", true);
    let _ = view.append_items(&[
        &fit,
        &fill,
        &original,
        &sep(),
        &item(ids::ZOOM_IN, &labeled(keymap, "Zoom In", Action::ZoomIn)),
        &item(ids::ZOOM_OUT, &labeled(keymap, "Zoom Out", Action::ZoomOut)),
        &sep(),
        &fullscreen,
        &recursive,
        &show,
        &text,
        &item(ids::REFRESH, &labeled(keymap, "Refresh", Action::Refresh)),
        &slideshow,
        &step_down,
        &step_up,
        &sep(),
        &toolbar,
        &info,
        &full_exif,
        &item(
            ids::FOLDER_TREE,
            &labeled(keymap, "Show Folder Tree", Action::FolderTree),
        ),
        &export_mode,
        &toggle_panels,
    ]);

    // Browse's (task #260), only while it's behind its switch: View ▸ Browse and Show Sidebar before Show Toolbar, and
    // File ▸ New Folder after Open Folder.
    if crate::browse_pane::kind().is_some() {
        let _ = view.insert(&selection.browse, 15);
        let _ = view.insert(&selection.browse_grid, 16);
        let _ = view.insert(&selection.browse_list, 17);
        let _ = view.insert(&selection.sidebar, 18);
        let _ = file.insert(&selection.new_folder, 2);
    }

    // Go — folder navigation (Explorer's Alt+↑/←/→ idioms; hints from the live keymap).
    let go = Submenu::new("&Go", true);
    let go_to_page = MenuItem::with_id(
        ids::GO_TO_PAGE,
        labeled(keymap, "Go to Page…", Action::GoToPage),
        false,
        None,
    );
    let _ = go.append_items(&[
        &go_to_page,
        &item(
            ids::GO_TO_FIRST,
            &labeled(keymap, "First Photo", Action::GoToFirst),
        ),
        &item(
            ids::GO_TO_LAST,
            &labeled(keymap, "Last Photo", Action::GoToLast),
        ),
        &sep(),
        &item(
            ids::OPEN_PARENT,
            &labeled(keymap, "Parent Folder", Action::OpenParent),
        ),
        // Browse's address field (task #380): Ctrl+L and Alt+D, as in Explorer.
        &MenuItem::with_id(
            Action::GoToFolder.id(),
            labeled(keymap, "Go to Folder\u{2026}", Action::GoToFolder),
            crate::browse_pane::kind().is_some(),
            None,
        ),
        &MenuItem::with_id(
            Action::ConnectToServer.id(),
            labeled(keymap, CONNECT_TO_SERVER, Action::ConnectToServer),
            crate::browse_pane::kind().is_some(),
            None,
        ),
        &sep(),
        &item(
            ids::PREV_FOLDER,
            &labeled(keymap, "Previous Folder", Action::PrevFolder),
        ),
        &item(
            ids::NEXT_FOLDER,
            &labeled(keymap, "Next Folder", Action::NextFolder),
        ),
    ]);

    // Compare (task #43): both start disabled (empty deck at launch);
    // `apply_menu_to_native` drives enabled/checked from `MenuState`.
    let compare_pin = CheckMenuItem::with_id(
        ids::COMPARE_PIN,
        labeled(keymap, "Pin for Compare", Action::ComparePin),
        false,
        false,
        None,
    );
    let compare_toggle = MenuItem::with_id(
        ids::COMPARE_TOGGLE,
        labeled(keymap, "Compare with Pinned", Action::CompareToggle),
        false,
        None,
    );

    // Held for runtime re-labelling (task #142, `ContextHints`).
    let next = item(ids::NEXT, &labeled(keymap, NEXT_LABEL, Action::Next));
    let play_pause = item(
        ids::PLAY_PAUSE,
        &labeled(keymap, PLAY_PAUSE_LABEL, Action::PlayPause),
    );
    let rotate = [
        (ids::ROTATE_RIGHT, "Rotate Right", Action::RotateCw),
        (ids::ROTATE_LEFT, "Rotate Left", Action::RotateCcw),
    ]
    .map(|(id, words, action)| item(id, &labeled(keymap, words, action)));
    let image = Submenu::new("&Image", true);
    let _ = image.append_items(&[
        &next,
        &item(ids::PREVIOUS, &labeled(keymap, "Previous", Action::Prev)),
        &item(ids::RANDOM, &labeled(keymap, "Random", Action::Random)),
        &item(
            ids::RANDOM_PREV,
            &labeled(keymap, "Previous Random", Action::RandomPrev),
        ),
        &sep(),
        &rotate[0],
        &rotate[1],
        &sep(),
        &compare_pin,
        &compare_toggle,
    ]);

    // Playback (task #99) — everything time-based in one place: the transport, and the track
    // choices beside it. Mirrors the macOS bar, which is the owner's call (2026-07-15) over a
    // View ▸ Subtitles flyout, and for the reason IINA and VLC both land here: the audio and
    // subtitle pickers belong side by side, and "View" is where neither belongs. The transport
    // items moved here out of Image, which keeps the still-image verbs.
    //
    // The Subtitle Track flyout starts empty; `App::refresh_subtitle_track_menu` fills it from
    // the file on screen. macOS pulls its rows in `NSMenuDelegate.menuNeedsUpdate` (fires as
    // the menu opens, so it can never be stale); muda has no such hook — the tree is built
    // once and only its checkmarks are mirrored — so the shell rebuilds this on change instead.
    let subtitle_tracks = Submenu::new("Subtitle Track", true);
    // The Audio Track flyout (task #99): audio and subtitles side by side is the reason
    // this menu exists. No toggle pairs with it — you can't turn audio *off* from a
    // track list (that's Mute) — and it sits above the subtitle pair, macOS-style.
    let titles = Submenu::new("Titles", false);
    let chapters = Submenu::new("Chapters", true);
    let audio_tracks = Submenu::new("Audio Track", true);
    let speeds = SpeedMenu::new(keymap);
    // When a song has played to its end, the next one in the folder starts (task #179).
    let play_folder = blaze_app_core::audio::enabled().then(|| {
        check_item(
            ids::PLAY_FOLDER,
            &labeled(keymap, "Play Folder", Action::PlayFolder),
        )
    });
    let playback = Submenu::new("&Playback", true);
    let _ = playback.append_items(&[
        &play_pause,
        &titles,
        &chapters,
        &speeds.menu,
        &item(
            ids::FRAME_NEXT,
            &labeled(keymap, "Next Frame", Action::FrameNext),
        ),
        &item(
            ids::FRAME_PREV,
            &labeled(keymap, "Previous Frame", Action::FramePrev),
        ),
        &sep(),
        &audio_tracks,
        // Two items, because they answer two different questions and neither may clobber the
        // other (owner, 2026-07-15): "Subtitles" is on/off — the `C` key's twin — and
        // "Subtitle Track" is *which*. Fusing them (an Off row inside the flyout, and no
        // toggle) was the defect: turning subtitles off had to forget the track you had
        // picked, so picking Chinese and toggling twice gave you English.
        &subtitles,
        &subtitle_tracks,
        &sep(),
        &mute_live_audio,
    ]);
    // What's said, in the sidebar (task #293): only where there are engines to hear it.
    if transcripts_offered() {
        let at = playback.items().len().saturating_sub(2); // above the mute pair
        let _ = playback.insert(
            &item(
                ids::TRANSCRIPT,
                &labeled(keymap, "Transcript", Action::ShowTranscript),
            ),
            at,
        );
    }
    if let Some(p) = &play_folder {
        let _ = playback.insert(p, 1); // under Play/Pause
    }

    let help = Submenu::new("&Help", true);
    let _ = help.append_items(&[
        &item(
            ids::DOCUMENTATION,
            &labeled(
                keymap,
                "Blaze Viewer Documentation ↗",
                Action::Documentation,
            ),
        ),
        &item(
            ids::HELP,
            &labeled(keymap, "Keyboard Shortcuts", Action::Help),
        ),
        &item(ids::ABOUT, &format!("About {}", blaze_app_core::APP_NAME)),
    ]);

    for sub in [&file, &edit, &view, &go, &image, &playback, &help] {
        if let Err(e) = menu.append(sub) {
            eprintln!("menu: failed to append submenu: {e}");
        }
    }
    let labeled = LABELED.with(|l| l.borrow_mut().take()).unwrap_or_default();
    let mut found = Vec::new();
    KeyHints::collect(&menu.items(), &labeled, &mut found);
    BuiltMenu {
        key_hints: KeyHints(found),
        menu,
        save_rotation,
        export,
        reveal_last_export,
        reveal,
        go_to_page,
        cancel_scan,
        undo,
        compare_pin,
        compare_toggle,
        subtitle_tracks,
        quick_sort,
        selection,
        audio_tracks,
        text: TextItems { sub: text, rotate },
        speeds,
        chapters,
        titles,
        context_hints: ContextHints { next, play_pause },
        checks: ViewChecks {
            fit,
            fill,
            original,
            recursive,
            shown,
            play_folder,
            fullscreen,
            slideshow,
            toolbar,
            info,
            full_exif,
            toggle_panels,
            mute_live_audio,
            subtitles,
            export_mode,
            step_down,
            step_up,
        },
    }
}

/// A shell-neutral description of the windowed menu bar for the **egui overlay** used on
/// Linux — where winit makes a raw X11/Wayland window, not a `gtk::ApplicationWindow`, so
/// muda has nothing to attach a native bar to (this is why Tauri uses `tao`, not winit).
/// Built from the same ids/labels/keymap hints as [`build_menu`] plus the live [`MenuState`]
/// for the check/enabled marks, so the egui bar and the Win/mac native bar stay in lockstep.
/// Clicks carry a [`MenuAction`] dispatched through the very same `App::dispatch_menu`.
#[cfg(all(unix, not(target_os = "macos")))]
pub struct MenuGroup {
    pub title: &'static str,
    pub items: Vec<MenuRow>,
}

/// One row of an egui menu dropdown: a dispatchable item or a separator.
#[cfg(all(unix, not(target_os = "macos")))]
pub enum MenuRow {
    Separator,
    Item {
        action: MenuAction,
        label: String,
        /// Right-aligned shortcut hint (live from the keymap), or empty.
        shortcut: String,
        enabled: bool,
        /// `Some(checked)` for a checkable item (draws a check column); `None` = plain.
        checked: Option<bool>,
    },
}

/// What the menus have to know of Browse.
#[cfg(all(unix, not(target_os = "macos")))]
#[derive(Default)]
pub struct BrowseMenu {
    /// It has the keys.
    pub keys: bool,
    /// While it's on screen: whether its sidebar is, and its layout.
    pub shown: Option<(bool, blaze_app_core::browse::Layout)>,
    /// What Move and Copy are called for the checked files, when they have something to do.
    pub put: Option<[String; 2]>,
}

/// Build the egui menu-bar model for the current [`MenuState`]. Mirrors [`build_menu`]'s
/// structure exactly (same groups, order, ids, labels), reading the check/enabled marks
/// from `s`. Kept beside `build_menu` on purpose — this file is the one place the two menu
/// presentations could drift, so they sit together.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn menu_bar_spec(
    keymap: &Keymap,
    s: &crate::contract::MenuState,
    chapter_steps: [bool; 2],
    has_titles: bool,
    browse: &BrowseMenu,
    commands: &FileCommands,
    text: Option<&text_menu::State>,
) -> Vec<MenuGroup> {
    let (browse_keys, put) = (browse.keys, &browse.put);
    let put_words = put_words(put);
    let (browse_shown, browse_layout) = (browse.shown.map(|b| b.0), browse.shown.map(|b| b.1));
    use crate::contract::ScaleMode;
    // A plain (uncheckable) item; `label` may carry a hardcoded "\tHint".
    let item = |action, label: &str, enabled| {
        let (label, shortcut) = match label.split_once('\t') {
            Some((l, h)) => (l.to_string(), h.to_string()),
            None => (label.to_string(), String::new()),
        };
        MenuRow::Item {
            action,
            label,
            shortcut,
            enabled,
            checked: None,
        }
    };
    // A checkable item (shows a check column tracking `checked`).
    let check = |action, label: &str, enabled, checked: bool| {
        let (label, shortcut) = match label.split_once('\t') {
            Some((l, h)) => (l.to_string(), h.to_string()),
            None => (label.to_string(), String::new()),
        };
        MenuRow::Item {
            action,
            label,
            shortcut,
            enabled,
            checked: Some(checked),
        }
    };
    let sep = || MenuRow::Separator;
    // Shortcut hint for a keymap-bound item, live from the user's bindings (as `labeled`),
    // in the current context: over a live video Next and Play/Pause swap (task #142).
    let l = |base, action| labeled_in(keymap, base, action, s.space_toggles_video);

    let mut groups = vec![
        MenuGroup {
            title: "File",
            items: vec![
                item(
                    MenuAction::OpenFile,
                    &l("Open File…", Action::OpenFile),
                    true,
                ),
                item(
                    MenuAction::OpenFolder,
                    &l("Open Folder…", Action::OpenFolder),
                    true,
                ),
                // Browse's, while it's on screen (task #360).
                item(
                    MenuAction::NewFolder,
                    "New Folder\tCtrl+Shift+N",
                    browse_shown.is_some(),
                ),
                item(
                    MenuAction::CancelScan,
                    "Stop Scanning",
                    s.cancel_scan_enabled,
                ),
                sep(),
                item(
                    MenuAction::SaveRotation,
                    "Save Rotation\tCtrl+S",
                    s.save_rotation_enabled,
                ),
                item(
                    MenuAction::Export,
                    &l("Export…", Action::ExportMode),
                    s.export_enabled,
                ),
                item(
                    MenuAction::RevealLastExport,
                    SHOW_EXPORT_IN_FILES,
                    s.reveal_last_export_enabled,
                ),
                item(MenuAction::Reveal, SHOW_IN_FILES, s.reveal_enabled),
                item(MenuAction::PutChecked(true), &put_words[0], put.is_some()),
                item(MenuAction::PutChecked(false), &put_words[1], put.is_some()),
                sep(),
                // As on the Mac (task #414): the commands about the photo or the selected rows, each followed by the one
                // that names the checked files. The core says the words.
                item(
                    MenuAction::Selection(Action::Rename),
                    &l(&commands.rename.title, Action::Rename),
                    commands.rename.enabled,
                ),
            ]
            .into_iter()
            .chain((!commands.advanced_rename.title.is_empty()).then(|| {
                item(
                    MenuAction::Selection(Action::AdvancedRename),
                    &l(&commands.advanced_rename.title, Action::AdvancedRename),
                    commands.advanced_rename.enabled,
                )
            }))
            .chain([
                item(
                    MenuAction::Selection(Action::RenameChecked),
                    &l(&commands.rename_checked.title, Action::RenameChecked),
                    commands.rename_checked.enabled,
                ),
                item(
                    MenuAction::Delete,
                    &l(&commands.trash.title, Action::Delete),
                    commands.trash.enabled,
                ),
                item(
                    MenuAction::Selection(Action::DeleteSelected),
                    &l(&commands.trash_checked.title, Action::DeleteSelected),
                    commands.trash_checked.enabled,
                ),
                item(
                    MenuAction::DeletePermanently,
                    &l(&commands.delete.title, Action::DeletePermanent),
                    commands.delete.enabled,
                ),
                // Only what was thrown away in Blaze since it was started (task #412).
                item(
                    MenuAction::Selection(Action::DeleteTrashed),
                    &l(
                        s.trashed.as_deref().unwrap_or(TRASHED_WORDS),
                        Action::DeleteTrashed,
                    ),
                    s.trashed.is_some(),
                ),
                sep(),
                item(MenuAction::Settings, "Settings…\tCtrl+,", true),
                sep(),
                item(MenuAction::Exit, "Exit\tEsc", true),
            ])
            .collect(),
        },
        MenuGroup {
            title: "Edit",
            items: vec![
                item(
                    MenuAction::Undo,
                    &format!("{}\tCtrl+Z", s.undo.as_deref().unwrap_or("Undo")),
                    s.undo.is_some(),
                ),
                sep(),
                item(
                    MenuAction::Selection(Action::ToggleSelected),
                    &l(&commands.check.title, Action::ToggleSelected),
                    commands.check.enabled,
                ),
                check(
                    MenuAction::Selection(Action::ShowSelected),
                    &l("Show Checked", Action::ShowSelected),
                    true,
                    s.selection.only,
                ),
                item(
                    MenuAction::Selection(Action::SelectAll),
                    &l(
                        all_label(browse_keys || !text_menu::is_photo(text)),
                        Action::SelectAll,
                    ),
                    s.compare_pin_enabled,
                ),
                // While Browse has the keys: the checked files it lists become its selection (task #361).
                item(
                    MenuAction::SelectChecked,
                    "Select Checked Files",
                    browse_keys,
                ),
                // Deselect All while the list has the keys, Uncheck All otherwise, in the core's words (task #414).
                item(
                    MenuAction::Selection(Action::DeselectAll),
                    &l(&commands.none.title, Action::DeselectAll),
                    commands.none.enabled,
                ),
                sep(),
                item(MenuAction::Copy, "Copy\tCtrl+C", true),
                item(MenuAction::CopyPath, "Copy File Path\tShift+Ctrl+C", true),
                item(
                    MenuAction::CopyImageText,
                    &l("Copy Text from Image", Action::CopyImageText),
                    true,
                ),
                item(
                    MenuAction::CopyGenerationPrompt,
                    &l("Copy Generation Prompt", Action::CopyGenerationPrompt),
                    true,
                ),
                item(
                    MenuAction::CopyGenerationData,
                    &l("Copy Generation Data", Action::CopyGenerationData),
                    true,
                ),
                sep(),
                item(
                    MenuAction::DescribeImage,
                    &l("Describe Image or Text", Action::DescribeImage),
                    true,
                ),
                item(
                    MenuAction::AskImage,
                    &l("Ask About Image…", Action::AskImage),
                    true,
                ),
                item(
                    MenuAction::CopyDescription,
                    &l("Copy AI Description", Action::CopyDescription),
                    true,
                ),
            ],
        },
        MenuGroup {
            title: "View",
            items: vec![
                check(
                    MenuAction::Fit,
                    &l("Fit", Action::ScaleFit),
                    true,
                    s.scale == ScaleMode::Fit,
                ),
                check(
                    MenuAction::Fill,
                    &l("Crop to Fill", Action::ScaleFill),
                    true,
                    s.scale == ScaleMode::Fill,
                ),
                check(
                    MenuAction::Original,
                    &l("Original 1:1", Action::ScaleOriginal),
                    true,
                    s.scale == ScaleMode::Original,
                ),
                sep(),
                item(MenuAction::ZoomIn, &l("Zoom In", Action::ZoomIn), true),
                item(MenuAction::ZoomOut, &l("Zoom Out", Action::ZoomOut), true),
                sep(),
                check(
                    MenuAction::Fullscreen,
                    &l("Quick Full Screen", Action::Fullscreen),
                    true,
                    s.fullscreen,
                ),
                check(
                    MenuAction::Recursive,
                    &l("Recursive (This Folder)", Action::Recursive),
                    true,
                    s.recursive,
                ),
                // Windows has these in a View ▸ Show submenu; this menu has no submenus, so they
                // keep their full names here. All of them are put in this one's place below.
                check(MenuAction::ShowArchives, "", true, false),
                item(MenuAction::Refresh, &l("Refresh", Action::Refresh), true),
                check(MenuAction::Slideshow, "Slideshow\tS", true, s.slideshow),
                // Retitled in Export mode, where `[` / `]` step the quality (task #89).
                item(
                    MenuAction::SlideshowFaster,
                    &format!("{}\t[", s.step_keys.labels().0),
                    s.step_keys.enabled(),
                ),
                item(
                    MenuAction::SlideshowSlower,
                    &format!("{}\t]", s.step_keys.labels().1),
                    s.step_keys.enabled(),
                ),
                sep(),
                check(
                    MenuAction::ToggleToolbar,
                    "Show Toolbar",
                    true,
                    s.show_toolbar,
                ),
                // Browse itself, and its sidebar while it's on screen (task #260).
                check(
                    MenuAction::Browse,
                    &l("Browse", Action::Browse),
                    crate::browse_pane::kind().is_some(),
                    browse_shown.is_some(),
                ),
                check(
                    MenuAction::Selection(Action::BrowseGrid),
                    &l("Browse as Grid", Action::BrowseGrid),
                    crate::browse_pane::kind().is_some(),
                    browse_shown.is_some()
                        && browse_layout == Some(blaze_app_core::browse::Layout::Grid),
                ),
                check(
                    MenuAction::Selection(Action::BrowseList),
                    &l("Browse as List", Action::BrowseList),
                    crate::browse_pane::kind().is_some(),
                    browse_shown.is_some()
                        && browse_layout == Some(blaze_app_core::browse::Layout::List),
                ),
                check(
                    MenuAction::BrowseSidebar,
                    "Show Sidebar",
                    browse_shown.is_some(),
                    browse_shown.unwrap_or(false),
                ),
                check(
                    MenuAction::Info,
                    &l("Show Image Info", Action::Info),
                    true,
                    s.info_basic,
                ),
                check(
                    MenuAction::FullExif,
                    &l("Show Detailed Info", Action::FullExif),
                    true,
                    s.info_full,
                ),
                item(
                    MenuAction::FolderTree,
                    &l("Show Folder Tree", Action::FolderTree),
                    true,
                ),
                check(
                    MenuAction::ExportMode,
                    &l("Export Mode", Action::ExportMode),
                    true,
                    s.export_mode,
                ),
                check(
                    MenuAction::TogglePanels,
                    "Hide Panels\tTab",
                    s.hide_panels_enabled,
                    s.panels_hidden,
                ),
            ],
        },
        MenuGroup {
            title: "Go",
            items: vec![
                item(
                    MenuAction::GoToPage,
                    &l("Go to Page…", Action::GoToPage),
                    s.go_to_page_enabled,
                ),
                item(
                    MenuAction::GoToFirst,
                    &l("First Photo", Action::GoToFirst),
                    true,
                ),
                item(
                    MenuAction::GoToLast,
                    &l("Last Photo", Action::GoToLast),
                    true,
                ),
                sep(),
                item(
                    MenuAction::OpenParent,
                    &l("Parent Folder", Action::OpenParent),
                    true,
                ),
                item(
                    MenuAction::Selection(Action::GoToFolder),
                    &l("Go to Folder\u{2026}", Action::GoToFolder),
                    crate::browse_pane::kind().is_some(),
                ),
                item(
                    MenuAction::Selection(Action::ConnectToServer),
                    &l(CONNECT_TO_SERVER, Action::ConnectToServer),
                    crate::browse_pane::kind().is_some(),
                ),
                sep(),
                item(
                    MenuAction::PrevFolder,
                    &l("Previous Folder", Action::PrevFolder),
                    true,
                ),
                item(
                    MenuAction::NextFolder,
                    &l("Next Folder", Action::NextFolder),
                    true,
                ),
            ],
        },
        MenuGroup {
            title: "Image",
            items: vec![
                item(MenuAction::Next, &l(NEXT_LABEL, Action::Next), true),
                item(MenuAction::Previous, &l("Previous", Action::Prev), true),
                item(MenuAction::Random, &l("Random", Action::Random), true),
                item(
                    MenuAction::RandomPrev,
                    &l("Previous Random", Action::RandomPrev),
                    true,
                ),
                sep(),
                item(
                    MenuAction::RotateRight,
                    &l("Rotate Right", Action::RotateCw),
                    text_menu::is_photo(text),
                ),
                item(
                    MenuAction::RotateLeft,
                    &l("Rotate Left", Action::RotateCcw),
                    text_menu::is_photo(text),
                ),
                sep(),
                check(
                    MenuAction::ComparePin,
                    &l("Pin for Compare", Action::ComparePin),
                    s.compare_pin_enabled,
                    s.compare_pinned_here,
                ),
                item(
                    MenuAction::CompareToggle,
                    &l("Compare with Pinned", Action::CompareToggle),
                    s.compare_toggle_enabled,
                ),
            ],
        },
        // Playback — the same grouping as the Windows/macOS bars (task #99), so the three
        // don't teach three different mental models. The one deliberate difference: **no
        // track flyout**. This bar is a hand-rolled egui dropdown with no submenu support, so
        // "which subtitle track" stays `Shift+C` here, and the item below advertises it. That
        // is why `SubtitleCycle` survives in the model at all — the native bars dropped it
        // once their flyout could answer the same question better.
        MenuGroup {
            title: "Playback",
            items: vec![
                item(
                    MenuAction::PlayPause,
                    &l(PLAY_PAUSE_LABEL, Action::PlayPause),
                    true,
                ),
                check(
                    MenuAction::PlayFolder,
                    &l("Play Folder", Action::PlayFolder),
                    true,
                    s.play_folder,
                ),
                item(MenuAction::DiscTitles, "Titles…", has_titles),
                item(
                    MenuAction::ChapterPrev,
                    &l("Previous Chapter", Action::ChapterPrev),
                    chapter_steps[0],
                ),
                item(
                    MenuAction::ChapterNext,
                    &l("Next Chapter", Action::ChapterNext),
                    chapter_steps[1],
                ),
                item(
                    MenuAction::SpeedSlower,
                    &l("Slower", Action::SpeedSlower),
                    true,
                ),
                item(
                    MenuAction::SpeedFaster,
                    &l("Faster", Action::SpeedFaster),
                    true,
                ),
                item(
                    MenuAction::FrameNext,
                    &l("Next Frame", Action::FrameNext),
                    true,
                ),
                item(
                    MenuAction::FramePrev,
                    &l("Previous Frame", Action::FramePrev),
                    true,
                ),
                sep(),
                // No flyouts in this hand-rolled bar (no submenu support), so "which
                // audio track" stays `A` here — this item is what advertises it, the
                // same reason `Next Subtitle Track` survives below.
                item(MenuAction::AudioCycle, "Next Audio Track\tA", true),
                check(
                    MenuAction::ToggleSubtitles,
                    "Subtitles\tC",
                    true,
                    s.subtitles,
                ),
                // Always enabled, like the toggle above it: the core answers "No subtitle
                // tracks" / "Reading tracks…" with a toast, which is a better answer than a
                // greyed-out item that explains nothing.
                item(
                    MenuAction::SubtitleCycle,
                    "Next Subtitle Track\tShift+C",
                    true,
                ),
                item(
                    MenuAction::ShowTranscript,
                    &l("Transcript", Action::ShowTranscript),
                    true,
                ),
                sep(),
                check(
                    MenuAction::MuteLiveAudio,
                    "Mute\tM",
                    true,
                    s.mute_live_audio,
                ),
            ],
        },
        MenuGroup {
            title: "Help",
            items: vec![
                item(
                    MenuAction::Documentation,
                    &l("Blaze Viewer Documentation ↗", Action::Documentation),
                    true,
                ),
                item(
                    MenuAction::Help,
                    &l("Keyboard Shortcuts", Action::Help),
                    true,
                ),
                item(
                    MenuAction::About,
                    &format!("About {}", blaze_app_core::APP_NAME),
                    true,
                ),
            ],
        },
    ];
    if !transcripts_offered() {
        for g in &mut groups {
            g.items.retain(|r| {
                !matches!(
                    r,
                    MenuRow::Item {
                        action: MenuAction::ShowTranscript,
                        ..
                    }
                )
            });
        }
    }
    // The kinds of files, as in View ▸ Show on Windows (task #290).
    for g in &mut groups {
        let here = |r: &MenuRow| matches!(r, MenuRow::Item { action, .. } if *action == MenuAction::ShowArchives);
        if let Some(at) = g.items.iter().position(here) {
            let kinds = shown_kinds().map(|(kind, action)| {
                let (words, on) = kind_state(kind, s);
                let hint = match action {
                    MenuAction::ShowKind(_) => String::new(),
                    _ => l("", action.to_action()),
                };
                check(action, &format!("Show {words}{hint}"), true, on)
            });
            g.items.splice(at..=at, kinds);
        }
    }
    // What Windows has in View > Text. A menu here has no flyouts, so it's one of its own, as long as there's a text (task #173).
    if let Some(text) = text {
        let one = |i: &text_menu::Item| match i.on {
            Some(on) => check(MenuAction::Text(i.command), &i.label, i.enabled, on),
            None => item(MenuAction::Text(i.command), &i.label, i.enabled),
        };
        let (mut items, mut encodings) = (Vec::new(), Vec::new());
        for row in text.rows(true, &text_source_keys(keymap)) {
            match row {
                text_menu::Row::Item(i) => items.push(one(&i)),
                text_menu::Row::Line => items.push(sep()),
                text_menu::Row::Encodings(all) => encodings = all.iter().map(one).collect(),
            }
        }
        if !encodings.is_empty() {
            items.push(sep());
            items.extend(encodings);
        }
        let view = groups.iter().position(|g| g.title == "View");
        let text = MenuGroup {
            title: "Text",
            items,
        };
        groups.insert(view.map_or(0, |v| v + 1), text);
    }
    // Play Folder only while audio is switched on (task #179).
    if !blaze_app_core::audio::enabled() {
        for g in &mut groups {
            g.items.retain(|r| {
                !matches!(
                    r,
                    MenuRow::Item {
                        action: MenuAction::PlayFolder,
                        ..
                    }
                )
            });
        }
    }
    groups
}

/// Keyboard/pointer state for the egui menu bar (Linux). The bar and its dropdown are
/// fully state-driven — pointer and keyboard both mutate this one struct, so hover and
/// arrow-key selection can never fight. Owned by the shell (`App`), rendered by
/// `panels_ui::menu_bar`, driven from the key handler via [`menu_nav_key`].
#[cfg(all(unix, not(target_os = "macos")))]
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct MenuNav {
    /// Which group's dropdown is open (index into the `menu_bar_spec` vec), or none.
    pub open: Option<usize>,
    /// Selected row in the open group (index into its `items`, item rows only). `None`
    /// after a mouse-open (no preselection — GTK/Windows behavior).
    pub sel: Option<usize>,
    /// Underline the title mnemonics (Alt is held) — the GTK "reveal on Alt" hint.
    pub alt_hint: bool,
}

/// A key press routed to the menu bar, in menu terms (the shell maps winit keycodes).
#[cfg(all(unix, not(target_os = "macos")))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKey {
    Esc,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    /// Enter / Space — activate the selected item.
    Activate,
    /// A plain letter while a menu is open: an item mnemonic (first letter of the label).
    Char(char),
    /// Alt+letter: a bar mnemonic (Alt+F → File), GTK/Windows style.
    AltChar(char),
    /// F10 toggles the first menu (the freedesktop menubar key).
    F10,
}

/// What [`menu_nav_key`] did with the key.
#[cfg(all(unix, not(target_os = "macos")))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKeyOutcome {
    /// Not a menu key in this state — let the app's keymap handle it.
    Ignored,
    /// The menu took it (state changed, or swallowed by an open dropdown's key grab).
    Consumed,
    /// Activate this item — the menu closed itself; the shell dispatches the action.
    Activate(MenuAction),
}

/// The bar mnemonic of a menu title: its first letter, lowercased (File → `f`).
#[cfg(all(unix, not(target_os = "macos")))]
fn mnemonic(title: &str) -> Option<char> {
    title.chars().next().map(|c| c.to_ascii_lowercase())
}

/// Whether row `i` is a selectable (enabled, non-separator) item.
#[cfg(all(unix, not(target_os = "macos")))]
fn selectable(items: &[MenuRow], i: usize) -> bool {
    matches!(items.get(i), Some(MenuRow::Item { enabled: true, .. }))
}

/// First selectable row, for opening a menu from the keyboard.
#[cfg(all(unix, not(target_os = "macos")))]
fn first_selectable(items: &[MenuRow]) -> Option<usize> {
    (0..items.len()).find(|&i| selectable(items, i))
}

/// Step the selection over the selectable rows, wrapping. `from = None` enters from the
/// top (Down) or bottom (Up), matching native menus.
#[cfg(all(unix, not(target_os = "macos")))]
fn step_selectable(items: &[MenuRow], from: Option<usize>, down: bool) -> Option<usize> {
    let n = items.len();
    if n == 0 {
        return None;
    }
    let start = match (from, down) {
        (Some(i), true) => i + 1,
        (Some(i), false) => i + n - 1, // mod-n step back
        (None, true) => 0,
        (None, false) => n - 1,
    };
    (0..n)
        .map(|k| {
            if down {
                (start + k) % n
            } else {
                (start + n - k) % n
            }
        })
        .find(|&i| selectable(items, i))
}

/// Drive the menu bar with one key press. Pure — no egui, no winit — so the
/// GTK/Windows-style rules live in one unit-tested place:
/// * closed: `Alt+mnemonic` or `F10` opens (selecting the first item); all else ignored.
/// * open: `Esc` closes; `←`/`→` switch menus; `↑`/`↓`/`Home`/`End` move the selection
///   (skipping separators + disabled rows, wrapping); `Enter`/`Space` activates; a letter
///   jumps to items starting with it (activating on a unique match); `Alt+mnemonic`
///   switches menus; `F10` closes. An open dropdown consumes every key it's fed.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn menu_nav_key(nav: &mut MenuNav, groups: &[MenuGroup], key: MenuKey) -> MenuKeyOutcome {
    use MenuKeyOutcome as Out;
    let open_group = |nav: &mut MenuNav, g: usize| {
        nav.open = Some(g);
        nav.sel = first_selectable(&groups[g].items);
    };
    let g = match nav.open {
        Some(g) => g,
        // Closed: only the open chords do anything.
        None => {
            return match key {
                MenuKey::AltChar(c) => {
                    match groups.iter().position(|gr| mnemonic(gr.title) == Some(c)) {
                        Some(g) => {
                            open_group(nav, g);
                            Out::Consumed
                        }
                        None => Out::Ignored,
                    }
                }
                MenuKey::F10 if !groups.is_empty() => {
                    open_group(nav, 0);
                    Out::Consumed
                }
                _ => Out::Ignored,
            };
        }
    };
    let items = &groups[g].items;
    match key {
        MenuKey::Esc | MenuKey::F10 => {
            nav.open = None;
            nav.sel = None;
        }
        MenuKey::Left => open_group(nav, (g + groups.len() - 1) % groups.len()),
        MenuKey::Right => open_group(nav, (g + 1) % groups.len()),
        MenuKey::Up => nav.sel = step_selectable(items, nav.sel, false),
        MenuKey::Down => nav.sel = step_selectable(items, nav.sel, true),
        MenuKey::Home => nav.sel = first_selectable(items),
        MenuKey::End => nav.sel = step_selectable(items, None, false),
        MenuKey::Activate => {
            if let Some(MenuRow::Item {
                action,
                enabled: true,
                ..
            }) = nav.sel.and_then(|i| items.get(i))
            {
                let action = *action;
                nav.open = None;
                nav.sel = None;
                return MenuKeyOutcome::Activate(action);
            }
        }
        MenuKey::AltChar(c) => {
            if let Some(g2) = groups.iter().position(|gr| mnemonic(gr.title) == Some(c)) {
                open_group(nav, g2);
            }
        }
        MenuKey::Char(c) => {
            // Item mnemonic: rows whose label starts with the letter. A unique match
            // activates; several matches cycle the selection through them.
            let matches: Vec<usize> = (0..items.len())
                .filter(|&i| {
                    selectable(items, i)
                        && matches!(&items[i], MenuRow::Item { label, .. }
                            if label.chars().next().map(|l| l.to_ascii_lowercase()) == Some(c))
                })
                .collect();
            match matches.as_slice() {
                [] => {}
                [only] => {
                    if let Some(MenuRow::Item { action, .. }) = items.get(*only) {
                        let action = *action;
                        nav.open = None;
                        nav.sel = None;
                        return MenuKeyOutcome::Activate(action);
                    }
                }
                many => {
                    let next = many
                        .iter()
                        .find(|&&i| nav.sel.is_none_or(|s| i > s))
                        .or(many.first());
                    nav.sel = next.copied();
                }
            }
        }
    }
    Out::Consumed
}

/// Show Source's keys, as the menus say them.
pub fn text_source_keys(keymap: &Keymap) -> String {
    shortcut_hint(keymap, Action::ShowSource, false)
}

/// Build the right-click **photo context menu** (task #41): a fresh popup of the most
/// common per-photo commands, shown over the image at the cursor. Reuses the menu-bar item
/// ids, so a click dispatches through the same [`action_for`] → [`Action`] path as the bar
/// (no parallel wiring) — muda ids need not be unique across menus. The set is curated from
/// [`ContextMenuState`](crate::contract::ContextMenuState): **Play** only when the photo has
/// motion, **Show in Finder/Explorer** for files and disc folders. Works in the borderless
/// fullscreen speed mode too, where the menu bar is hidden — its whole point.
pub fn build_context_menu(
    state: &crate::contract::ContextMenuState,
    quick_sort_slots: &[blaze_app_core::quick_sort::QuickSortSlot],
    keymap: &Keymap,
    text: Option<&text_menu::State>,
    text_selected: bool,
) -> Menu {
    let menu = Menu::new();
    let sep = || PredefinedMenuItem::separator();

    // What belongs to a text leads, as on the Mac (task #173).
    let photo = text_menu::is_photo(text);
    if let Some(text) = text {
        if text_selected && !photo {
            let _ = menu.append(&item(ids::COPY, "Copy\tCtrl+C"));
        }
        if !photo {
            let all = item(Action::SelectAll.id(), "Select All\tCtrl+A");
            let _ = menu.append_items(&[&all, &sep()]);
        }
        let keys = text_source_keys(keymap);
        append_text(&text.rows(false, &keys), |row| _ = menu.append(row));
        let _ = menu.append(&sep());
    }
    // A PDF text selection leads (task #182, Mac parity).
    if state.has_text_selection {
        let _ = menu.append_items(&[&item(ids::COPY_PDF_TEXT, "Copy Text\tCtrl+C"), &sep()]);
    }
    // Navigation.
    let _ = menu.append_items(&[
        &item(ids::NEXT, "Next"),
        &item(ids::PREVIOUS, "Previous"),
        &item(ids::RANDOM, "Random"),
        &item(ids::RANDOM_PREV, "Previous Random"),
    ]);
    // Transforms.
    if photo {
        let _ = menu.append_items(&[
            &sep(),
            &item(ids::ROTATE_LEFT, "Rotate Left"),
            &item(ids::ROTATE_RIGHT, "Rotate Right"),
        ]);
    }
    // Compare (task #43): the pin item flips to its unpin reading on the pinned photo;
    // the flip appears only once a pin exists (matching the menu bar's enable gate).
    let pin_label = if state.compare_pinned_here {
        "Unpin from Compare"
    } else {
        "Pin for Compare"
    };
    let _ = menu.append_items(&[
        &sep(),
        &item(Action::ToggleSelected.id(), select_label(state.selected)),
    ]);
    if photo {
        let _ = menu.append(&item(ids::COMPARE_PIN, pin_label));
    }
    if state.compare_pinned && photo {
        let _ = menu.append(&item(ids::COMPARE_TOGGLE, "Compare with Pinned"));
    }
    // Play/Pause only for a photo with a motion component (animated / Live Photo).
    if state.has_motion {
        let _ = menu.append(&item(ids::PLAY_PAUSE, "Play/Pause"));
    }
    // Auto-advance slideshow (a toggle — one label covers start + stop).
    let _ = menu.append_items(&[&sep(), &item(ids::SLIDESHOW, "Start/Stop Slideshow")]);
    // Clipboard group.
    let _ = menu.append(&sep());
    if photo {
        // Always pixels, even with text selected (Ctrl+C prefers the selection).
        let words = match state.pdf_page {
            true => "Copy Page as Image",
            false => "Copy Image",
        };
        let _ = menu.append(&item(ids::COPY_PAGE_IMAGE, words));
    } else if !text_selected {
        // With nothing selected, Copy means the file.
        let _ = menu.append(&item(ids::COPY, "Copy File"));
    }
    let details = match photo {
        true => "Copy Image Details",
        false => "Copy Details",
    };
    let _ = menu.append_items(&[
        &item(ids::COPY_PATH, "Copy File Path"),
        &item(ids::COPY_IMAGE_DETAILS, details),
    ]);
    if photo {
        let _ = menu.append(&item(ids::COPY_IMAGE_TEXT, "Copy Text from Image"));
    }
    // Quick Sort moves individual files only. A disc can be revealed but never moved.
    if state.can_modify_file {
        let sub = Submenu::new("Quick Sort", true);
        fill_quick_sort(&sub, quick_sort_slots, keymap);
        let _ = menu.append_items(&[&sep(), &sub]);
    }
    // No generation-metadata items here (owner, 2026-08-04). They act on the
    // Details panel's Generation section and live as buttons on its heading —
    // where they are in front of the data they copy, and where they appear only
    // for the images that have any. This menu is for commands that apply to any
    // photo. Both remain in the Edit menu and are bindable in Settings.
    // AI image description (task #44).
    if !text.is_some_and(|t| t.sums_up) {
        let _ = menu.append_items(&[
            &sep(),
            &item(ids::DESCRIBE, "Describe Image"),
            &item(ids::ASK_IMAGE, "Ask About Image…"),
            &item(ids::COPY_DESCRIPTION, "Copy AI Description"),
        ]);
    } else {
        let _ = menu.append_items(&[
            &sep(),
            &item(ids::DESCRIBE, "Summarize Text"),
            &item(ids::COPY_DESCRIPTION, "Copy AI Summary"),
        ]);
    }
    // File group: Export (task #89 — any still, archive entries included), then Reveal.
    // The separator only when the group has a row (macOS parity).
    if state.can_export || state.can_reveal {
        let _ = menu.append(&sep());
    }
    if state.can_export {
        let _ = menu.append(&item(ids::EXPORT, "Export…"));
    }
    // Reveal a file or disc folder (archive entries have no path). The label follows
    // the platform idiom, matching the File-menu item.
    if state.can_reveal {
        let reveal_label = SHOW_IN_FILES;
        let _ = menu.append(&item(ids::REVEAL, reveal_label));
    }
    // Fullscreen toggle, last. The label tracks the live mode — vital in the fullscreen
    // speed mode, where the menu bar is hidden and this is the only pointer route out.
    let fullscreen_label = if state.fullscreen {
        "Exit Quick Full Screen"
    } else {
        "Enter Quick Full Screen"
    };
    let _ = menu.append_items(&[&sep(), &item(ids::FULLSCREEN, fullscreen_label)]);
    menu
}

/// What a folder's right-click menu in the Folders panel offers (task #286).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderPick {
    Reveal,
    CopyPath,
    /// A Quick Sort Key row's slot. When the folder already has that key, it takes it away.
    Key(usize),
}

const FOLDER_REVEAL: &str = "folder_menu:reveal";
const FOLDER_COPY_PATH: &str = "folder_menu:copy_path";
const FOLDER_KEY_PREFIX: &str = "folder_menu:key:";

/// The folder menu's ids, kept apart from the menu bar's so [`action_for`] never sees them.
pub fn folder_pick(id: &str) -> Option<FolderPick> {
    match id {
        FOLDER_REVEAL => Some(FolderPick::Reveal),
        FOLDER_COPY_PATH => Some(FolderPick::CopyPath),
        other => Some(FolderPick::Key(
            other.strip_prefix(FOLDER_KEY_PREFIX)?.parse().ok()?,
        )),
    }
}

/// Build a folder's right-click menu (task #286), the Mac's list: Show in File Explorer, Copy
/// Path, then Quick Sort Key ▸ `1` to `7` with a check at the folder's own key.
pub fn build_folder_menu(keys: &[blaze_app_core::quick_sort::FolderKey]) -> Menu {
    let menu = Menu::new();
    // Like every Quick Sort menu: what's set, then Configure Slots…, the way to set one up.
    let sub = Submenu::new("Quick Sort Key", true);
    if keys.is_empty() {
        let none = MenuItem::with_id("folder_quick_sort_none", "No Quick Sort Keys", false, None);
        let _ = sub.append(&none);
    }
    for key in keys {
        let id = format!("{FOLDER_KEY_PREFIX}{}", key.slot);
        let text = mnemonic_safe(&key.title);
        let _ = sub.append(&CheckMenuItem::with_id(id, text, true, key.on, None));
    }
    let _ = sub.append(&PredefinedMenuItem::separator());
    let _ = sub.append(&item(ids::QUICK_SORT_SETTINGS, "Configure Slots\u{2026}"));
    let _ = menu.append_items(&[
        &item(FOLDER_REVEAL, SHOW_IN_FILES),
        &item(FOLDER_COPY_PATH, "Copy Path"),
        &PredefinedMenuItem::separator(),
        &sub,
    ]);
    menu
}

#[cfg(test)]
mod tests {
    /// No menu command that means something of its own in Browse goes past it: each goes to the core as the menu's
    /// (`CoreEvent::MenuAction`), which asks Browse first. Every id of the menus, read from this file, and every action
    /// as the Edit and File menus have them (Armin: File ▸ Delete deleted the photo on screen while a folder was
    /// selected in Browse).
    #[test]
    fn a_command_with_a_meaning_in_browse_goes_by_way_of_the_core() {
        use blaze_app_core::browse_keys::{of_command, Meaning};
        let source = include_str!("menu.rs");
        let ids_mod = &source[source.find("pub mod ids {").expect("the ids")..];
        let ids_mod = &ids_mod[..ids_mod.find("\n}").expect("their end")];
        let ids: Vec<&str> = ids_mod
            .lines()
            .filter_map(|l| l.trim().strip_prefix("pub const "))
            .filter_map(|l| l.split('"').nth(1))
            .collect();
        assert!(ids.len() > 20, "the ids were read: {}", ids.len());
        let mut actions: Vec<MenuAction> = ids.iter().filter_map(|id| action_for(id)).collect();
        actions.extend(Action::ALL.iter().map(|&a| MenuAction::Selection(a)));
        actions.extend(Action::ALL.iter().filter_map(|a| action_for(a.id())));
        let browse_has_it = |m: MenuAction| {
            !matches!(
                of_command(m.to_action()),
                Meaning::Viewer | Meaning::AboutThePhoto | Meaning::Nothing
            )
        };
        // The photo's own menu: its right-click gives the photo the keys first.
        let photos_own =
            |m: MenuAction| matches!(m, MenuAction::CopyPdfText | MenuAction::CopyPageImage);
        // Browse's own commands, which the shell runs on Browse: their action is only a stand-in (Refresh, Select All).
        let browses_own = |m: MenuAction| {
            matches!(
                m,
                MenuAction::SelectChecked
                    | MenuAction::NewFolder
                    | MenuAction::PutChecked(_)
                    | MenuAction::BrowseSidebar
                    | MenuAction::Browse
            )
        };
        let past: Vec<MenuAction> = actions
            .into_iter()
            .filter(|&m| shell_runs(m) && browse_has_it(m) && !photos_own(m) && !browses_own(m))
            .collect();
        assert!(past.is_empty(), "these go past Browse: {past:?}");
        // And those that matter most don't.
        for m in [
            MenuAction::Delete,
            MenuAction::Selection(Action::Rename),
            MenuAction::Copy,
        ] {
            assert!(!shell_runs(m) && browse_has_it(m), "{m:?}");
        }
    }

    use super::*;
    use crate::keymap::KeyChord;

    /// A folder's Quick Sort Key flyout ends with Configure Slots…, like every other Quick Sort
    /// menu, and with nothing set it says so rather than being greyed out.
    #[test]
    fn a_folders_quick_sort_key_menu_offers_configure_slots() {
        let rows = |keys: &[blaze_app_core::quick_sort::FolderKey]| {
            let menu = build_folder_menu(keys);
            let items = menu.items();
            let sub = items.iter().find_map(|i| i.as_submenu().cloned()).unwrap();
            let rows: Vec<(String, bool)> = sub
                .items()
                .iter()
                .filter_map(|i| match (i.as_menuitem(), i.as_check_menuitem()) {
                    (Some(m), _) => Some((m.id().as_ref().to_string(), m.is_enabled())),
                    (_, Some(c)) => Some((c.id().as_ref().to_string(), c.is_enabled())),
                    _ => None,
                })
                .collect();
            (sub.is_enabled(), rows)
        };
        let configure = (ids::QUICK_SORT_SETTINGS.to_string(), true);
        assert_eq!(
            rows(&[]),
            (
                true,
                vec![("folder_quick_sort_none".into(), false), configure.clone()]
            )
        );
        let key = blaze_app_core::quick_sort::FolderKey {
            slot: 2,
            title: "Keepers".into(),
            on: false,
        };
        assert_eq!(
            rows(&[key]),
            (
                true,
                vec![(format!("{FOLDER_KEY_PREFIX}2"), true), configure]
            )
        );
    }

    #[test]
    fn a_folder_menu_pick_is_never_a_menu_bar_action() {
        assert_eq!(folder_pick(FOLDER_REVEAL), Some(FolderPick::Reveal));
        assert_eq!(folder_pick(FOLDER_COPY_PATH), Some(FolderPick::CopyPath));
        assert_eq!(folder_pick("folder_menu:key:6"), Some(FolderPick::Key(6)));
        assert_eq!(folder_pick("folder_menu:key:x"), None);
        assert_eq!(folder_pick(ids::REVEAL), None);
        for id in [FOLDER_REVEAL, FOLDER_COPY_PATH, "folder_menu:key:0"] {
            assert!(action_for(id).is_none(), "{id}");
        }
    }

    /// A small three-menu bar for the nav tests: File(Open, Quit), Edit(sep-heavy,
    /// with a disabled row), View(checkable) — enough shape for every rule.
    #[cfg(all(unix, not(target_os = "macos")))]
    fn bar() -> Vec<MenuGroup> {
        let item = |action, label: &str, enabled| MenuRow::Item {
            action,
            label: label.to_string(),
            shortcut: String::new(),
            enabled,
            checked: None,
        };
        vec![
            MenuGroup {
                title: "File",
                items: vec![
                    item(MenuAction::OpenFile, "Open File…", true),
                    item(MenuAction::OpenFolder, "Open Folder…", true),
                    MenuRow::Separator,
                    item(MenuAction::Exit, "Quit", true),
                ],
            },
            MenuGroup {
                title: "Edit",
                items: vec![
                    MenuRow::Separator,
                    item(MenuAction::Undo, "Undo", false),
                    item(MenuAction::Copy, "Copy", true),
                ],
            },
            MenuGroup {
                title: "View",
                items: vec![item(MenuAction::Slideshow, "Slideshow", true)],
            },
        ]
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn alt_mnemonic_opens_the_menu_and_selects_the_first_item() {
        let (groups, mut nav) = (bar(), MenuNav::default());
        assert_eq!(
            menu_nav_key(&mut nav, &groups, MenuKey::AltChar('f')),
            MenuKeyOutcome::Consumed
        );
        assert_eq!((nav.open, nav.sel), (Some(0), Some(0)));
        // Alt+E while open switches menus — and skips Edit's leading separator +
        // disabled Undo to land on Copy.
        menu_nav_key(&mut nav, &groups, MenuKey::AltChar('e'));
        assert_eq!((nav.open, nav.sel), (Some(1), Some(2)));
        // An unknown mnemonic while closed is ignored (falls through to the keymap).
        let mut closed = MenuNav::default();
        assert_eq!(
            menu_nav_key(&mut closed, &groups, MenuKey::AltChar('z')),
            MenuKeyOutcome::Ignored
        );
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn f10_toggles_and_esc_closes() {
        let (groups, mut nav) = (bar(), MenuNav::default());
        menu_nav_key(&mut nav, &groups, MenuKey::F10);
        assert_eq!(nav.open, Some(0));
        menu_nav_key(&mut nav, &groups, MenuKey::F10);
        assert_eq!(nav.open, None);
        menu_nav_key(&mut nav, &groups, MenuKey::F10);
        assert_eq!(
            menu_nav_key(&mut nav, &groups, MenuKey::Esc),
            MenuKeyOutcome::Consumed // Esc is EATEN — it must never fall through to quit
        );
        assert_eq!((nav.open, nav.sel), (None, None));
        // Esc with everything closed is not a menu key.
        assert_eq!(
            menu_nav_key(&mut nav, &groups, MenuKey::Esc),
            MenuKeyOutcome::Ignored
        );
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn arrows_wrap_and_skip_separators_and_disabled() {
        let (groups, mut nav) = (bar(), MenuNav::default());
        menu_nav_key(&mut nav, &groups, MenuKey::AltChar('f'));
        // Down: Open File(0) → Open Folder(1) → skips the separator(2) → Quit(3) → wraps.
        menu_nav_key(&mut nav, &groups, MenuKey::Down);
        assert_eq!(nav.sel, Some(1));
        menu_nav_key(&mut nav, &groups, MenuKey::Down);
        assert_eq!(nav.sel, Some(3));
        menu_nav_key(&mut nav, &groups, MenuKey::Down);
        assert_eq!(nav.sel, Some(0));
        // Up from the top wraps to the bottom.
        menu_nav_key(&mut nav, &groups, MenuKey::Up);
        assert_eq!(nav.sel, Some(3));
        menu_nav_key(&mut nav, &groups, MenuKey::End);
        assert_eq!(nav.sel, Some(3));
        menu_nav_key(&mut nav, &groups, MenuKey::Home);
        assert_eq!(nav.sel, Some(0));
        // Left/Right cycle the menus (wrapping) and reselect the first item.
        menu_nav_key(&mut nav, &groups, MenuKey::Left);
        assert_eq!((nav.open, nav.sel), (Some(2), Some(0)));
        menu_nav_key(&mut nav, &groups, MenuKey::Right);
        assert_eq!((nav.open, nav.sel), (Some(0), Some(0)));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn enter_activates_and_letters_jump() {
        let (groups, mut nav) = (bar(), MenuNav::default());
        menu_nav_key(&mut nav, &groups, MenuKey::AltChar('f'));
        menu_nav_key(&mut nav, &groups, MenuKey::End);
        assert_eq!(
            menu_nav_key(&mut nav, &groups, MenuKey::Activate),
            MenuKeyOutcome::Activate(MenuAction::Exit)
        );
        assert_eq!(nav.open, None, "activation closes the menu");
        // A unique letter match activates immediately (Q → Quit)…
        menu_nav_key(&mut nav, &groups, MenuKey::AltChar('f'));
        assert_eq!(
            menu_nav_key(&mut nav, &groups, MenuKey::Char('q')),
            MenuKeyOutcome::Activate(MenuAction::Exit)
        );
        // …an ambiguous one cycles the selection through the matches (O → the two Opens).
        menu_nav_key(&mut nav, &groups, MenuKey::AltChar('f'));
        menu_nav_key(&mut nav, &groups, MenuKey::Char('o'));
        assert_eq!(nav.sel, Some(1), "sel was 0, next 'O' match is row 1");
        menu_nav_key(&mut nav, &groups, MenuKey::Char('o'));
        assert_eq!(nav.sel, Some(0), "wraps back to the first match");
        // A letter matching nothing is swallowed, not dispatched.
        assert_eq!(
            menu_nav_key(&mut nav, &groups, MenuKey::Char('x')),
            MenuKeyOutcome::Consumed
        );
        // Enter with no selection is swallowed and keeps the menu open.
        let mut fresh = MenuNav {
            open: Some(0),
            sel: None,
            alt_hint: false,
        };
        assert_eq!(
            menu_nav_key(&mut fresh, &groups, MenuKey::Activate),
            MenuKeyOutcome::Consumed
        );
        assert_eq!(fresh.open, Some(0));
    }

    #[test]
    fn image_labels_carry_the_users_keymap_shortcut() {
        let km = Keymap::defaults();
        // The animation actions the Image menu added surface their default chords…
        assert_eq!(shortcut_hint(&km, Action::PlayPause, false), "P");
        assert_eq!(shortcut_hint(&km, Action::FrameNext, false), ".");
        assert_eq!(shortcut_hint(&km, Action::FramePrev, false), ",");
        // …and a label reads "base\thint" (a bound nav action too).
        assert_eq!(
            labeled(&km, "Play/Pause Animation", Action::PlayPause),
            "Play/Pause Animation\tP",
        );
        assert!(labeled(&km, "Next", Action::Next).starts_with("Next\t"));

        // It tracks a *customized* binding, not a hardcoded guess.
        let mut custom = Keymap::defaults();
        let chord = KeyChord::parse("Shift+P").expect("valid chord");
        custom.set_slot(Action::PlayPause, 0, chord);
        assert_eq!(
            shortcut_hint(&custom, Action::PlayPause, false),
            chord.to_string()
        );
        assert_eq!(
            labeled(&custom, "Play/Pause Animation", Action::PlayPause),
            format!("Play/Pause Animation\t{chord}"),
        );

        // Over a live video Next and Play/Pause swap hints (task #142).
        assert_eq!(
            labeled_in(&km, NEXT_LABEL, Action::Next, true),
            "Next\tShift+Space"
        );
        assert_eq!(
            labeled_in(&km, PLAY_PAUSE_LABEL, Action::PlayPause, true),
            "Play/Pause\tSpace"
        );
        assert_eq!(
            labeled_in(&km, NEXT_LABEL, Action::Next, false),
            "Next\tSpace"
        );

        // An unbound action falls back to the plain label (no trailing tab).
        let mut cleared = Keymap::defaults();
        cleared.clear_slot(Action::FrameNext, 0);
        assert_eq!(
            labeled(&cleared, "Next Frame", Action::FrameNext),
            "Next Frame"
        );
    }

    /// The commands that name the checked files have menu ids of their own, and show their keys as the keymap has them, a
    /// remapped one included (task #414). Their words are the core's (`command_target`).
    #[test]
    fn the_checked_files_commands_have_their_own_items() {
        for action in [Action::RenameChecked, Action::DeleteSelected] {
            assert_eq!(action_for(action.id()), Some(MenuAction::Selection(action)));
        }
        let mut keymap = Keymap::defaults();
        let chord = KeyChord::parse("Ctrl+Alt+R").expect("valid chord");
        keymap.set_slot(Action::RenameChecked, 0, chord);
        assert_eq!(
            labeled(
                &keymap,
                "Rename 12 Checked Files\u{2026}",
                Action::RenameChecked
            ),
            format!("Rename 12 Checked Files\u{2026}\t{chord}")
        );
    }

    #[test]
    fn action_for_maps_every_known_id() {
        // Each id resolves to exactly the action the keyboard path triggers.
        assert_eq!(action_for(ids::OPEN_FILE), Some(MenuAction::OpenFile));
        assert_eq!(action_for(ids::OPEN_FOLDER), Some(MenuAction::OpenFolder));
        assert_eq!(action_for(ids::CANCEL_SCAN), Some(MenuAction::CancelScan));
        assert_eq!(
            action_for(ids::SAVE_ROTATION),
            Some(MenuAction::SaveRotation)
        );
        assert_eq!(action_for(ids::EXPORT), Some(MenuAction::Export));
        assert_eq!(
            action_for(ids::REVEAL_LAST_EXPORT),
            Some(MenuAction::RevealLastExport)
        );
        assert_eq!(action_for(ids::REVEAL), Some(MenuAction::Reveal));
        assert_eq!(action_for(ids::DELETE), Some(MenuAction::Delete));
        assert_eq!(
            action_for(ids::DELETE_PERMANENTLY),
            Some(MenuAction::DeletePermanently)
        );
        let trashed = MenuAction::Selection(Action::DeleteTrashed);
        assert_eq!(action_for(Action::DeleteTrashed.id()), Some(trashed));
        assert_eq!(action_for(ids::SETTINGS), Some(MenuAction::Settings));
        assert_eq!(action_for(ids::EXIT), Some(MenuAction::Exit));
        assert_eq!(action_for(ids::UNDO), Some(MenuAction::Undo));
        assert_eq!(action_for(ids::COPY), Some(MenuAction::Copy));
        assert_eq!(action_for(ids::COPY_PATH), Some(MenuAction::CopyPath));
        assert_eq!(
            action_for(ids::COPY_IMAGE_DETAILS),
            Some(MenuAction::CopyImageDetails)
        );
        assert_eq!(
            action_for(ids::COPY_IMAGE_TEXT),
            Some(MenuAction::CopyImageText)
        );
        assert_eq!(action_for(ids::FIT), Some(MenuAction::Fit));
        assert_eq!(action_for(ids::FILL), Some(MenuAction::Fill));
        assert_eq!(action_for(ids::ORIGINAL), Some(MenuAction::Original));
        assert_eq!(action_for(ids::ZOOM_IN), Some(MenuAction::ZoomIn));
        assert_eq!(action_for(ids::ZOOM_OUT), Some(MenuAction::ZoomOut));
        assert_eq!(action_for(ids::FULLSCREEN), Some(MenuAction::Fullscreen));
        assert_eq!(action_for(ids::RECURSIVE), Some(MenuAction::Recursive));
        assert_eq!(action_for(ids::SLIDESHOW), Some(MenuAction::Slideshow));
        assert_eq!(
            action_for(ids::SLIDESHOW_FASTER),
            Some(MenuAction::SlideshowFaster)
        );
        assert_eq!(
            action_for(ids::SLIDESHOW_SLOWER),
            Some(MenuAction::SlideshowSlower)
        );
        assert_eq!(action_for(ids::EXPORT_MODE), Some(MenuAction::ExportMode));
        assert_eq!(action_for(ids::TOOLBAR), Some(MenuAction::ToggleToolbar));
        assert_eq!(action_for(ids::INFO), Some(MenuAction::Info));
        assert_eq!(action_for(ids::FULL_EXIF), Some(MenuAction::FullExif));
        assert_eq!(
            action_for(ids::TOGGLE_PANELS),
            Some(MenuAction::TogglePanels)
        );
        assert_eq!(action_for(ids::GO_TO_FIRST), Some(MenuAction::GoToFirst));
        assert_eq!(action_for(ids::GO_TO_LAST), Some(MenuAction::GoToLast));
        assert_eq!(action_for(ids::NEXT), Some(MenuAction::Next));
        assert_eq!(action_for(ids::PREVIOUS), Some(MenuAction::Previous));
        assert_eq!(action_for(ids::RANDOM), Some(MenuAction::Random));
        assert_eq!(action_for(ids::RANDOM_PREV), Some(MenuAction::RandomPrev));
        assert_eq!(action_for(ids::ROTATE_RIGHT), Some(MenuAction::RotateRight));
        assert_eq!(action_for(ids::ROTATE_LEFT), Some(MenuAction::RotateLeft));
        assert_eq!(action_for(ids::PLAY_PAUSE), Some(MenuAction::PlayPause));
        assert_eq!(action_for(ids::FRAME_NEXT), Some(MenuAction::FrameNext));
        assert_eq!(action_for(ids::FRAME_PREV), Some(MenuAction::FramePrev));
        assert_eq!(action_for(ids::HELP), Some(MenuAction::Help));
        assert_eq!(
            action_for("documentation").unwrap().to_action().id(),
            "documentation"
        );
        assert_eq!(action_for(ids::ABOUT), Some(MenuAction::About));
        for action in [
            Action::ToggleSelected,
            Action::SelectAll,
            Action::DeleteSelected,
        ] {
            assert_eq!(action_for(action.id()).unwrap().to_action(), action);
        }
        assert_eq!(
            action_for("sort_selected:3"),
            Some(MenuAction::SortSelected(3))
        );
        assert_eq!(action_for("sort_selected:x"), None);
    }

    /// A text can't be rotated. Its picture can, and a photo.
    #[test]
    fn a_text_has_no_rotate() {
        let built = build_menu(&Keymap::defaults());
        let mut text = text_menu::State::SAMPLE;
        let can = || built.text.rotate.each_ref().map(|i| i.is_enabled());
        assert_eq!(can(), [true; 2]);
        built.text.show(Some(&text), "");
        assert_eq!(can(), [false; 2]);
        text.picture = true;
        built.text.show(Some(&text), "");
        assert_eq!(can(), [true; 2]);
        text.picture = false;
        built.text.show(Some(&text), "");
        built.text.show(None, "");
        assert_eq!(can(), [true; 2]);
    }

    /// View > Show: every kind that's switched on has an item, whose id leads back to it. What Blaze can't show has none.
    #[test]
    fn view_show_has_every_kind() {
        blaze_app_core::text_file::switch(true);
        let built = build_menu(&Keymap::defaults());
        let mut kinds = Vec::new();
        for (kind, action) in shown_kinds() {
            let id = match action {
                MenuAction::ShowKind(_) => format!("{}{}", ids::SHOW_KIND_PREFIX, kind as usize),
                _ => action.to_action().id().to_string(),
            };
            assert_eq!(action_for(&id), Some(action), "{id}");
            let words = find_text(&built.menu.items(), &id).expect(&id);
            let words = words.split('\t').next().unwrap();
            assert_eq!(words.replace("&&", "&"), kind.words());
            kinds.push(kind);
        }
        assert!(kinds.contains(&Media::Photo) && kinds.contains(&Media::Code));
        assert!(!kinds.contains(&Media::Other));
        let past_the_last = format!("{}{}", ids::SHOW_KIND_PREFIX, Media::ALL.len());
        assert_eq!(action_for(&past_the_last), None);
    }

    /// The item has no mark for something between on and off, so its words say it.
    #[test]
    fn code_that_goes_by_the_folder_says_so() {
        let mut s = crate::contract::MenuState {
            viewed: blaze_app_core::media::Types::default().with(Media::Code, true),
            ..Default::default()
        };
        let state = |s: &_, kind| kind_state(kind, s);
        assert_eq!(state(&s, Media::Code), ("Code & Data".into(), true));
        assert!(!state(&s, Media::Photo).1);
        s.code_by_folder = true;
        let words = "Code & Data (Automatic)";
        assert_eq!(state(&s, Media::Code), (words.into(), false));
        assert_eq!(state(&s, Media::Photo).0, "Photos");
    }

    /// Configure Slots… opens Settings on its Quick Sort tab, from either flyout. It used to
    /// share the plain Settings id, which opens General.
    #[test]
    fn configure_slots_opens_the_quick_sort_tab() {
        assert_eq!(
            action_for(ids::QUICK_SORT_SETTINGS),
            Some(MenuAction::QuickSortSettings)
        );
        assert_eq!(MenuAction::QuickSortSettings.to_action(), Action::Settings);
        let slots = vec![blaze_app_core::quick_sort::QuickSortSlot::default(); 3];
        let quick = Submenu::new("Quick Sort", true);
        fill_quick_sort(&quick, &slots, &Keymap::defaults());
        let selected = Submenu::new("Move Checked To", true);
        fill_sort_selected(&selected, &slots, true);
        assert_eq!(selected.text(), "Move Checked To", "no slot set: Move");
        for sub in [quick, selected] {
            let last = sub.items().pop().expect("a footer");
            let item = last
                .as_menuitem()
                .expect("Configure Slots… is a plain item");
            assert_eq!(item.text(), "Configure Slots\u{2026}");
            assert_eq!(item.id().as_ref(), ids::QUICK_SORT_SETTINGS);
        }
    }

    /// With nothing selected, File ▸ Move Selected To's folders are greyed out, as Delete Selected
    /// is; Configure Slots… stays, being the way to set one up.
    #[test]
    fn move_selected_to_waits_for_a_selection() {
        let folder = blaze_app_core::quick_sort::QuickSortSlot {
            folder: Some(std::path::PathBuf::from(r"C:\keepers")),
            label: String::new(),
            mode: blaze_app_core::quick_sort::SortMode::Move,
        };
        let sub = Submenu::new("Move Checked To", true);
        let enabled = |sub: &Submenu| -> Vec<(String, bool)> {
            let items = sub.items();
            let plain = items.iter().filter_map(|i| i.as_menuitem());
            plain
                .map(|i| (i.id().as_ref().to_string(), i.is_enabled()))
                .collect()
        };
        fill_sort_selected(&sub, &[folder], false);
        let quick = (ids::QUICK_SORT_SETTINGS.to_string(), true);
        let slot = format!("{}0", ids::SORT_SELECTED_PREFIX);
        assert_eq!(enabled(&sub), [(slot.clone(), false), quick.clone()]);
        enable_sort_selected(&sub, true);
        assert_eq!(enabled(&sub), [(slot.clone(), true), quick.clone()]);
        enable_sort_selected(&sub, false);
        assert_eq!(enabled(&sub), [(slot, false), quick]);
    }

    /// A key changed in Settings shows in the menu at once (muda labels are set once, at build).
    #[test]
    fn a_changed_shortcut_shows_in_the_menu_at_once() {
        let mut keymap = Keymap::defaults();
        let built = build_menu(&keymap);
        let label = |keymap: &Keymap, id: &str| {
            let labels = built.key_hints.labels(keymap);
            labels.into_iter().find(|(i, _)| i == id).map(|(_, l)| l)
        };
        assert_eq!(
            label(&keymap, ids::GO_TO_FIRST).as_deref(),
            Some("First Photo\tHome")
        );
        assert_eq!(label(&keymap, ids::REFRESH).as_deref(), Some("Refresh\tF5"));
        keymap.set_slot(Action::GoToFirst, 0, KeyChord::parse("Ctrl+Home").unwrap());
        keymap.set_slot(Action::Refresh, 0, KeyChord::parse("Ctrl+F5").unwrap());
        assert_eq!(
            label(&keymap, ids::GO_TO_FIRST).as_deref(),
            Some("First Photo\tCtrl+Home")
        );
        assert_eq!(
            label(&keymap, ids::REFRESH).as_deref(),
            Some("Refresh\tCtrl+F5")
        );
        built.key_hints.refresh(&keymap);
        // The words stay as they are. (muda gives the hint back with them on Linux.)
        let text = find_text(&built.menu.items(), ids::GO_TO_FIRST);
        assert_eq!(
            text.as_deref().and_then(|t| t.split('\t').next()),
            Some("First Photo")
        );
        // Hints of their own, and the context items, are left alone.
        for id in [
            ids::EXIT,
            ids::SETTINGS,
            ids::NEXT,
            ids::PLAY_PAUSE,
            ids::QUICK_SORT_SETTINGS,
        ] {
            assert_eq!(label(&keymap, id), None, "{id}");
        }
        assert!(built.key_hints.0.len() >= 20, "{}", built.key_hints.0.len());
    }

    fn find_text(items: &[muda::MenuItemKind], id: &str) -> Option<String> {
        items.iter().find_map(|it| {
            if let Some(sub) = it.as_submenu() {
                return find_text(&sub.items(), id);
            }
            if let Some(m) = it.as_menuitem() {
                return (m.id().as_ref() == id).then(|| m.text());
            }
            it.as_check_menuitem()
                .filter(|c| c.id().as_ref() == id)
                .map(|c| c.text())
        })
    }

    #[test]
    fn action_for_rejects_unknown_ids() {
        assert_eq!(action_for(""), None);
        assert_eq!(action_for("not_a_real_id"), None);
        assert_eq!(action_for("OPEN_FILE"), None); // case-sensitive
    }

    // ── The Playback ▸ Subtitle Track flyout (task #99) ──────────────────

    use blaze_app_core::tracks::{PickerRow, AUTOMATIC_ROW, OFF_ROW};

    /// The core's canonical picker list for a file with three renderable tracks, with the
    /// tick sitting where `Automatic` resolved it (row 3) — the shape
    /// `subtitle::picker_choices` guarantees: `Off`, `Automatic`, then the tracks.
    fn picker() -> Vec<PickerRow> {
        let row = |label: &str, active| PickerRow {
            label: label.to_string(),
            active,
        };
        vec![
            row(OFF_ROW, false),
            row(AUTOMATIC_ROW, false),
            row("English · SubRip", false),
            row("English SDH · SubRip", true),
            row("Chinese · ASS", false),
        ]
    }

    #[test]
    fn a_track_id_round_trips_through_its_menu_id() {
        // The encoding the flyout writes is the one the dispatcher reads — the pair only
        // works if they agree, so pin them together.
        for row in [0usize, 3, 42] {
            let id = format!("{}{row}", ids::SUBTITLE_TRACK_PREFIX);
            assert_eq!(subtitle_track_row(&id), Some(row));
        }
        // Not a track id: every constant id, and junk. A stray/foreign event is ignored.
        assert_eq!(subtitle_track_row(ids::TOGGLE_SUBTITLES), None);
        assert_eq!(subtitle_track_row(ids::SUBTITLE_CYCLE), None);
        assert_eq!(subtitle_track_row(""), None);
        assert_eq!(subtitle_track_row("subtitle_track:"), None);
        assert_eq!(subtitle_track_row("subtitle_track:-1"), None);
        assert_eq!(subtitle_track_row("subtitle_track:abc"), None);
        // The two dispatchers must not both claim an id, or a click would fire twice.
        assert_eq!(action_for("subtitle_track:2"), None);
    }

    #[test]
    fn the_flyout_drops_the_off_row_without_renumbering_the_rest() {
        // THE load-bearing property. `Off` is the toggle's job, so the flyout hides it — but
        // the row index it hands back is the core's, and renumbering would select a
        // different track than the one the user read.
        let rows = subtitle_track_rows(&picker(), true, true);
        let tracks: Vec<(usize, &str, bool)> = rows
            .iter()
            .filter_map(|r| match r {
                TrackRow::Track { row, label, active } => Some((*row, label.as_str(), *active)),
                _ => None,
            })
            .collect();
        assert_eq!(
            tracks,
            vec![
                (1, AUTOMATIC_ROW, false),
                (2, "English · SubRip", false),
                (3, "English SDH · SubRip", true), // the tick rides along untouched
                (4, "Chinese · ASS", false),
            ],
            "row 0 is hidden; every surviving row keeps its index into picker_choices"
        );
        assert!(
            !rows
                .iter()
                .any(|r| matches!(r, TrackRow::Track { label, .. } if label == OFF_ROW)),
            "the Off row must not appear beside the toggle that owns it"
        );
        // Automatic is a different kind of answer from the tracks, so it gets a divider.
        assert_eq!(rows[1], TrackRow::Separator);
    }

    #[test]
    fn the_flyout_keeps_the_three_empty_answers_apart() {
        // Three different facts, and collapsing any pair of them is a lie. The list is empty
        // in all three cases, so only the flags tell them apart.
        assert_eq!(
            subtitle_track_rows(&[], false, false),
            vec![TrackRow::Note("No Video")]
        );
        // …and "no video" outranks the rest: "Reading Tracks…" over a photograph is nonsense.
        assert_eq!(
            subtitle_track_rows(&picker(), false, true),
            vec![TrackRow::Note("No Video")]
        );
        // A video whose probe hasn't landed. NOT "no subtitles" — that would be a confident
        // lie about a file we haven't finished reading.
        assert_eq!(
            subtitle_track_rows(&[], true, false),
            vec![TrackRow::Note("Reading Tracks…")]
        );
        // Probed, and genuinely none. `picker_choices` returns a bare `[Off]` here — which,
        // once Off is dropped, is indistinguishable from empty. Hence the flag.
        let off_only = vec![PickerRow {
            label: OFF_ROW.to_string(),
            active: true,
        }];
        assert_eq!(
            subtitle_track_rows(&off_only, true, true),
            vec![TrackRow::Note("No Subtitle Tracks")]
        );
    }

    // -- the Playback ▸ Audio Track flyout (task #99) -------------------------

    fn arow(label: &str, active: bool) -> PickerRow {
        PickerRow {
            label: label.to_string(),
            active,
        }
    }

    #[test]
    fn chapter_commands_and_dynamic_rows_do_not_alias_item_or_track_actions() {
        assert_eq!(
            action_for("chapter_next").unwrap().to_action(),
            Action::ChapterNext
        );
        assert_eq!(
            action_for("chapter_prev").unwrap().to_action(),
            Action::ChapterPrev
        );
        assert_eq!(chapter_row("chapter:42:7"), Some((42, 7)));
        assert_eq!(title_row("title:12:5"), Some((12, 5)));
        assert_eq!(title_row("chapter:12:5"), None);
        assert_eq!(title_row("title:12:5:0"), None);
        for bad in [
            "chapter:1",
            "chapter:22:-1",
            "audio_track:9",
            "chapter:2:5:6",
        ] {
            assert_eq!(chapter_row(bad), None);
        }
    }

    #[test]
    fn an_audio_track_id_round_trips_through_its_menu_id() {
        for row in [0usize, 3, 42] {
            let id = format!("{}{row}", ids::AUDIO_TRACK_PREFIX);
            assert_eq!(audio_track_row(&id), Some(row));
        }
        assert_eq!(audio_track_row(ids::MUTE_LIVE_AUDIO), None);
        assert_eq!(audio_track_row(""), None);
        assert_eq!(audio_track_row("audio_track:"), None);
        assert_eq!(audio_track_row("audio_track:abc"), None);
        // The dispatchers must not both claim an id, or a click would fire twice —
        // and the two flyouts' namespaces must not bleed into each other.
        assert_eq!(action_for("audio_track:2"), None);
        assert_eq!(subtitle_track_row("audio_track:2"), None);
        assert_eq!(audio_track_row("subtitle_track:2"), None);
    }

    /// The audio flyout shows **every** picker row at its canonical index — there is no
    /// `Off`/`Automatic` to hide (you can't turn audio off from a track list; that's
    /// Mute) and therefore no separator either.
    #[test]
    fn the_audio_flyout_lists_every_row_at_its_canonical_index() {
        let picker = vec![
            arow("English · E-AC-3 · 5.1", true),
            arow("French · AAC · Stereo", false),
        ];
        assert_eq!(
            audio_track_rows(&picker, true, true),
            vec![
                TrackRow::Track {
                    row: 0,
                    label: "English · E-AC-3 · 5.1".into(),
                    active: true,
                },
                TrackRow::Track {
                    row: 1,
                    label: "French · AAC · Stereo".into(),
                    active: false,
                },
            ]
        );
    }

    /// The same three honest empty answers as the subtitle flyout, never collapsed.
    #[test]
    fn the_audio_flyout_keeps_the_three_empty_answers_apart() {
        assert_eq!(
            audio_track_rows(&[], false, false),
            vec![TrackRow::Note("No Video")]
        );
        assert_eq!(
            audio_track_rows(&[arow("English · AAC", true)], false, true),
            vec![TrackRow::Note("No Video")]
        );
        assert_eq!(
            audio_track_rows(&[], true, false),
            vec![TrackRow::Note("Reading Tracks…")]
        );
        assert_eq!(
            audio_track_rows(&[], true, true),
            vec![TrackRow::Note("No Audio Tracks")]
        );
    }

    /// The Linux bar's cycle item dispatches through the same action the `A` key uses.
    #[test]
    fn the_audio_cycle_item_maps_to_audio_next() {
        assert_eq!(action_for(ids::AUDIO_CYCLE), Some(MenuAction::AudioCycle));
        assert_eq!(MenuAction::AudioCycle.to_action(), Action::AudioNext);
    }
}
