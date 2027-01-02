//! The **egui rich panels** for the winit shell (task #54 Phase 4): Help, the Inspector
//! (Details / Text / Describe), Export mode's panel (task #89), and the folder tree, laid
//! out over the photo by the
//! [`egui_overlay`](crate::egui_overlay). These consume the same shell-neutral panel
//! models the macOS SwiftUI panels do (`blaze_app_core::panels` / `fs_tree`), so the two
//! shells render one design in two skins — this file is the Windows/egui skin, aiming
//! for parity with the native SwiftUI panels.
//!
//! The build path is pure: [`PanelFrame::snapshot`] copies the panel data out of the
//! core so the egui closure holds no `&AppCore`, and [`build`] pushes any interaction
//! into a [`PanelAction`] list the shell applies afterward.

use blaze_app_core::app_core_impl::archive_look::Contents;
use blaze_app_core::archive_card::Sign;
use blaze_app_core::export_panel::{
    dims_label, ExportPanel, FormatChoice, PngCompression, SizeChoice,
};
use blaze_app_core::export_preview::Side;
use blaze_app_core::panels::{
    DescribeBody, DescribePanel, DetailRow, DetailsPanel, HelpPanel, InspectorSnapshot, TextBody,
    TextPanel,
};
use blaze_app_core::settings::InfoLineAlign;
use blaze_app_core::{documentation, fs_tree, Action, AppCore, InspectorTab, LeftTab};
use blaze_ui::icon::{Icon, Tone};
use blaze_ui::paint_vtext;
use blaze_ui::Palette;
use egui::{Align2, Color32, FontFamily, FontId, RichText, Rounding, Stroke};
use std::collections::HashMap;
use std::path::PathBuf;

/// The inset of a panel from the window edge (SwiftUI `Layout.edge`).
const EDGE: f32 = 24.0;
/// The shared panel corner radius (SwiftUI `panelBackground(cornerRadius: 12)`).
const PANEL_RADIUS: f32 = 12.0;
/// Help panel fixed width (SwiftUI `width: 520`).
const HELP_WIDTH: f32 = 520.0;
/// Inspector default width (SwiftUI `inspectorWidth` default 360). Now user-resizable via the
/// shared drag handle on its **left** edge (task #83); the live width rides on
/// [`PanelFrame::inspector_width`] and this is only the startup default.
const INSPECTOR_WIDTH: f32 = 360.0;
/// Inspector resize bounds. Higher floor than the left pane — the Details table + tab bar want
/// the room, and the Inspector never needs to get as narrow (owner call).
const INSPECTOR_WIDTH_MIN: f32 = 300.0;
const INSPECTOR_WIDTH_MAX: f32 = 560.0;
/// Left-pane (Folders / Thumbnails) default width. Now user-resizable via the shared drag
/// handle (task #83) — the live width rides on [`PanelFrame::pane_width`]; this is only the
/// startup default. One knob for both tabs (the Inspector idiom).
const TREE_WIDTH: f32 = 280.0;
/// Left-pane resize bounds (owner-tuned). Below the floor the tab bar has no room to stay
/// legible; the ceiling keeps the pane from eating the photo.
const PANE_WIDTH_MIN: f32 = 212.0;
const PANE_WIDTH_MAX: f32 = 620.0;
/// Left-pane tab-bar mode thresholds (task #83). As the pane narrows the tab pills shed content
/// in two steps for a clean fit: icon **+ label** when wide, **label-only** (icons dropped) in
/// the middle band, **icon-only** (labels dropped) near the floor.
const TAB_ICON_LABEL_MIN: f32 = 264.0;
const TAB_LABEL_ONLY_MIN: f32 = 232.0;
/// Inspector pair-row label column width. Wider than SwiftUI's 116 so long EXIF field names
/// (PhotographicSensitivity, FocalLengthIn35mmFilm, DateTimeDigitized…) fit on one line before
/// wrapping — values are mostly short or extreme-and-wrapping anyway, so the label gets the
/// room. The smaller 13px label helps too.
const PAIR_LABEL_W: f32 = 156.0;
/// Inspector Details type size — the folder-tree name size (13) so the metadata table stays
/// dense and long values wrap less; bold spans (filename / section titles) get a hair more.
const DETAIL_SIZE: f32 = 13.0;
const DETAIL_HEADER_SIZE: f32 = 13.5;
/// Help panel metrics: descriptions + section headings at the title size (compact), keycaps a
/// touch smaller. Rows are a fixed height with tight spacing so the table doesn't sprawl.
const HELP_TEXT_SIZE: f32 = 13.5;
const HELP_KEY_SIZE: f32 = 12.0;
const HELP_ROW_H: f32 = 21.0;
const HELP_KEYCAP_H: f32 = 18.0;
/// Keycap corner radius (shared by the Help rows and the welcome buttons' nesting math).
const KEYCAP_RADIUS: f32 = 5.0;
const HELP_SECTION_H: f32 = 22.0;
/// Top/bottom breathing margin for the (tall) Help panel — smaller than the corner panels'
/// `EDGE` so its long content fits at ordinary window heights (see `help_panel`).
const HELP_EDGE: f32 = 8.0;
/// Small left pad for help text (section headings + descriptions) inside the content box so
/// they don't jam against the section bar's left edge — applied equally so they stay aligned.
const HELP_TEXT_PAD: f32 = 4.0;
/// Tree indent per depth level + base leading (SwiftUI `depth * 14 + 10`).
const TREE_INDENT: f32 = 14.0;
const TREE_BASE_INDENT: f32 = 10.0;
/// Fixed width of the chevron / spinner column (so names align whether or not a row has a
/// disclosure triangle).
const CHEVRON_W: f32 = 16.0;
/// Folder-icon size in a tree row.
const TREE_ICON_SIZE: f32 = 15.0;
/// Folder-name (and up-row) type size — a touch smaller than body so the tree stays dense.
const TREE_NAME_SIZE: f32 = 13.0;
/// Height of one tree row (each `up_row` / `tree_row` allocates exactly this). The scroll
/// region is sized from the row count without egui's (circular) auto-measure — using the
/// pitch `TREE_ROW_H + 1` (this height + the 1px inter-row gap) so a fitting tree never clips
/// its last row or shows a needless scrollbar.
const TREE_ROW_H: f32 = 25.0;

/// An interaction a panel produced this frame, applied to the core by the shell.
pub enum PanelAction {
    CloseHelp,
    CloseInspector,
    CloseTree,
    SelectTab(InspectorTab),
    /// A left-pane tab-bar click (Folders | Thumbnails, task #83). Only pushed when the
    /// clicked tab isn't already showing, so applying it never toggle-closes the pane —
    /// it rides the same `⇧F`/`⇧T` actions the keyboard does (macOS `showLeftTab` parity).
    SelectLeftTab(LeftTab),
    /// The Thumbnails panel's ✕ — close the left pane (it's on the Thumbnails tab).
    CloseThumbs,
    /// The left pane's resize handle was dragged — the shell stores the new width (shared by
    /// both tabs) and re-renders at it next frame.
    SetPaneWidth(f32),
    /// The Inspector's resize handle was dragged — the shell stores the new width.
    SetInspectorWidth(f32),
    /// The left pane's resize-handle strip rect (egui **points**), reported every render so the
    /// shell can own the resize cursor geometrically (lag-free crossing in from the photo —
    /// egui's per-frame hover cursor was the source of the flicker).
    PaneResizeZone(egui::Rect),
    /// The Inspector's resize-handle strip rect (egui **points**), same purpose as
    /// [`PaneResizeZone`](Self::PaneResizeZone) for the right-anchored panel.
    InspectorResizeZone(egui::Rect),
    /// A thumbnail cell click: absolute jump + instant thumb-preview present (`thumb_jump`).
    ThumbClick(usize),
    /// A click on a thumbnail's circle (task #259).
    ThumbSelect(usize),
    /// The pointer has come to the small count in the corner, or left it.
    PointAtCount(bool),
    /// All | Selected above the strip.
    ShowOnlySelected(bool),
    /// Move or copy everything that's selected to this Quick Sort slot.
    SortSelected(u8),
    /// Configure Slots…: Settings on its Quick Sort tab.
    QuickSortSettings,
    /// The strip's visible + overscan inclusive index ranges — the demand window that fills
    /// and eviction protect (reported only when the range changes).
    ThumbViewport {
        visible: (usize, usize),
        overscan: (usize, usize),
    },
    /// The user grabbed the strip (not our own follow animation): detach auto-follow.
    ThumbUserScrolled,
    /// A programmatic follow-scroll landed — hand the generation back so FollowState knows
    /// its animation ended (and stale generations are ignored).
    ThumbScrollDone(u64),
    CopyDetails,
    CopyText,
    /// The Text tab's PDF section: copy the page's own text (task #182).
    CopyPageText,
    /// The text file beside the picture (task #173).
    CopyCaption,
    CopyDescribe,
    CopyTranscript,
    /// A word in the transcript was clicked: go to it (task #293).
    TranscriptGo {
        paragraph: usize,
        offset: usize,
    },
    /// The time of a chapter in Details was clicked (task #341).
    ListedChapter(usize),
    /// Closer to the waveform, or further away (task #326).
    WaveformZoom(bool),
    /// Back to where it was before a jump.
    WaveformBack,
    /// Keep the heard sentence in view, or stop (someone scrolled away).
    TranscriptFollow(bool),
    /// What's looked for in the transcript changed.
    TranscriptSearch(String),
    /// The search field took the keys (a click in it), or let them go.
    TranscriptSearchFocus(bool),
    /// Choose a place found and go there.
    TranscriptPlace(usize),
    /// What's looked for in a text file changed (task #173).
    TextFind(String),
    /// That field took the keys, or let them go.
    TextFindFocus(bool),
    TextFindNext {
        back: bool,
    },
    TextFindClose,
    /// Whether capitals count, and whether it's an expression.
    TextFindHow(blaze_app_core::text_file::pattern::How),
    /// A line of a book's contents: go there, or show and hide what's below it.
    ContentsGo(usize),
    ContentsFold(usize),
    /// An arrow below a book's page that's a photo: on, or back.
    TurnBook(bool),
    /// A piece of the line between them: this part of the book, counted from 0.
    BookPart(usize),
    /// A click on the switch between a file's sides (task #173).
    ShowSide(blaze_app_core::app_core_impl::text_forms::Side),
    /// Read the file's own subtitles, or what's heard.
    TranscriptFrom(blaze_app_core::app_core_impl::transcript_tab::TextFrom),
    Ask,
    /// A button on a [`DetailRow::Section`] heading was clicked (task #137) — run
    /// its `Action` verbatim. Generic on purpose: a section button is already
    /// expressed as an `Action`, so this needs no new variant per button and the
    /// button cannot drift from the menu item running the same command.
    DispatchAction(blaze_app_core::action::Action),
    TreeToggle(PathBuf),
    TreeOpen(PathBuf),
    /// A folder row was right-clicked (task #286): Show in File Explorer, Copy Path and its
    /// Quick Sort Key. Never an archive's row or the "up" row.
    FolderMenu(PathBuf),
    TreeExtendUp,
    /// A step of the Thumbnails path bar (task #185): the folder, archive or PDF's folder to go
    /// up to, through `AppCore::open_breadcrumb` (the Mac bar's path, so the two can't drift).
    OpenBreadcrumb(PathBuf),
    /// An **archive** tree row was clicked (a `.zip`/`.7z` folder deck — task #66). Resolved
    /// by index through `AppCore::tree_activate`: re-scope the deck to that internal folder,
    /// back out to the whole archive (the root row), or open the disk folder containing the
    /// archive (the `up` row). The `Tree{Toggle,Open,ExtendUp}` actions above are the disk
    /// `FsTree` equivalents; archives have no chevron/expand model.
    TreeActivate(usize),
    /// The scan pill's **Cancel** button — stop the in-flight folder scan (keeps what's
    /// streamed in so far). Applied by the shell as `cancel_scan_command`.
    CancelScan,
    DiscNotice {
        id: u64,
        browse: bool,
    },
    /// Export mode's panel (task #89, rung 2): a control changed — applied through the
    /// core's `export_set_*` setters (the core re-signals `PanelsChanged`).
    ExportFormat(FormatChoice),
    /// The current format's quality.
    ExportQuality(u8),
    /// WebP's / JPEG XL's Lossless switch.
    ExportLossless(bool),
    ExportPngCompression(PngCompression),
    ExportSize(SizeChoice),
    /// The Size menu's **Custom…** — the core opens the Custom Size dialog.
    ExportCustomSize,
    /// The preview's Export / Original control (rung 3).
    ExportPreviewSide(Side),
    /// "Show at export size" (review F20).
    ExportPreviewOwnSize(bool),
    /// A Strip-metadata-off category (plan § 3.7).
    ExportKeep(blaze_app_core::export_panel::MetadataKind, bool),
    ExportStripMetadata(bool),
    /// The panel's ✕ — leave Export mode.
    ExportClose,
    /// The panel's **Export…** button — export with its settings (the save dialog follows).
    ExportCommit,
    /// The welcome screen's **Open File** / **Open Folder** buttons.
    OpenFile,
    OpenFolder,
    /// The play hint was clicked — play the motion item (same as the `P` key).
    PlayPause,
    /// The button on the card of a file that Blaze can't show.
    OpenOther,
    /// A failure card's **Open Microsoft Store**: open this `ms-windows-store:` page.
    OpenStore(String),
    /// The info line's playback bar was clicked/dragged (task #79 follow-up):
    /// seek the active video to this fraction of its duration.
    SeekVideo {
        fraction: f32,
        dragging: bool,
        /// The button is still down (press or drag), so audio stays paused.
        held: bool,
    },
    /// Pin the transient playback row while hovering or dragging its scrubber.
    VideoControlsHeld(bool),
    /// The playback row's play/pause button — toggle the video (same as `P`).
    MovieLevel(u8),
    MoviePicker(Option<(u64, PickerKind)>),
    MovieTrack {
        session: u64,
        deck: u64,
        kind: PickerKind,
        row: usize,
    },
    /// The pointer moved onto (`true`) / off (`false`) the play hint — the shell pins its
    /// auto-fade open while hovered.
    PlayHintHover(bool),
    /// A windowed menu-bar item was clicked (the Linux egui bar — see [`menu_bar`]). The shell
    /// dispatches it through `App::dispatch_menu`, the same path the native muda bar uses.
    #[cfg(all(unix, not(target_os = "macos")))]
    Menu(crate::menu::MenuAction),
    /// A **toolbar** button (task #61) fired a one-shot action — the shell dispatches it through
    /// `AppCore::dispatch_action`, the same path a keypress uses.
    ToolbarAction(blaze_app_core::Action),
    /// Show Browse or put it away (task #260): the toolbar's button and the welcome screen's Browse Files, as View ▸
    /// Browse and Ctrl+B.
    ToggleBrowse,
    /// A toolbar nav/random button was **pressed** — begin pointer hold-to-blaze for the action
    /// (`AppCore::begin_pointer_nav`): an initial advance now, then the self-paced blaze while held.
    ToolbarNavPress(blaze_app_core::Action),
    /// The held toolbar nav/random button was **released** (or the pointer left it) — stop blazing
    /// (`AppCore::end_pointer_nav`).
    ToolbarNavRelease,
}

/// The Inspector's visible state for one frame.
#[derive(Clone)]
pub struct InspectorFrame {
    pub guide: Option<documentation::Guide>,
    pub tab: InspectorTab,
    /// The tabs this file has: a recording has Details and Transcript (task #293).
    pub tabs: Vec<InspectorTab>,
    pub snapshot: InspectorSnapshot,
    /// The Transcript tab's text, while it's the one shown.
    pub transcript: Option<transcript::TranscriptView>,
}

/// The folder tree's visible state for one frame.
#[derive(Clone)]
pub struct TreeFrame {
    /// Disk-deck rows (the Finder-style [`fs_tree::FsTree`]); empty for archive/empty decks.
    pub rows: std::sync::Arc<Vec<fs_tree::Row>>,
    /// The disk deck's "up to parent" label; `None` for archive/empty decks (whose exit
    /// affordance rides inside [`archive`](Self::archive) as an `up`-flagged row).
    pub parent_name: Option<String>,
    /// Archive/empty-deck rows, from the core's v1 `folder_tree_panel`. When non-empty these
    /// render **instead of** [`rows`](Self::rows) — flat and click-to-activate. This is the
    /// winit skin's port of the macOS FFI's `folder_tree_panel` fallback: the panel used to
    /// read only `fs_tree_rows()`, which is disk-only, so a `.zip`/`.7z` deck (whose tree the
    /// core derives into `folder_tree_panel`) showed an empty "Folders" panel (task #66).
    pub archive: Vec<ArchiveTreeRow>,
    /// Whether the left pane has the Folders | Thumbnails tab bar (task #83) — true when a
    /// thumbnail strip presenter exists on this shell (`AppCore::native_thumbs`). When false
    /// the header is the plain "Folders" title.
    pub tabs: bool,
    /// A book is on the screen, and has contents.
    pub book: bool,
}

/// One flat archive-tree row — a folder inside a `.zip`/`.7z`, the archive root, a `…`
/// collapse marker, or the "up out of the archive" affordance. The winit skin's view of a
/// core `folder_tree_panel` row: no chevrons, because an archive folder **re-scopes** the
/// deck on click rather than expanding in place.
#[derive(Clone)]
pub struct ArchiveTreeRow {
    /// Position in the core `folder_tree_panel` — the argument to `AppCore::tree_activate`.
    pub index: usize,
    pub depth: u32,
    pub name: String,
    /// The current folder ("you are here"): accent open-folder icon + bold name.
    pub current: bool,
    /// The "up out of the archive" row (an up-arrow; opens the folder containing the archive).
    pub up: bool,
    /// A dim, inert `…` collapse marker for an over-deep chain.
    pub marker: bool,
    /// Whether the row carries a click target (`false` for markers).
    pub clickable: bool,
    pub count: Option<u64>,
}

/// The one-line info readout (`i`): `folder/name · W×H`, a codec badge, and a Live-Photo /
/// animation mark — placed in a bottom corner per the alignment setting. While a video
/// session is live it adds controls above a full-width timeline with elapsed and total time.
#[derive(Clone)]
pub struct InfoLine {
    pub main: String,
    pub codec: String,
    pub is_live: bool,
    pub is_animated: bool,
    /// A song or a recording (task #179): the waveform mark (many aren't music).
    pub is_audio: bool,
    pub align: blaze_app_core::settings::InfoLineAlign,
    pub progress: Option<InfoProgress>,
    /// Fade factor (0..=1): the shell ramps it over ~100 ms on appearance and
    /// disappearance (it keeps the last line rendering briefly for the out leg).
    pub fade: f32,
}

#[derive(Clone)]
pub struct ChapterBar {
    marks: std::sync::Arc<[blaze_decode::chapters::Chapter]>,
    duration: std::time::Duration,
    previous: bool,
    next: bool,
}

impl ChapterBar {
    pub fn sample() -> Self {
        Self {
            marks: [0, 30, 65, 130, 250, 410]
                .map(|s| {
                    blaze_decode::chapters::Chapter::new(std::time::Duration::from_secs(s), "")
                })
                .into(),
            duration: std::time::Duration::from_secs(541),
            previous: true,
            next: true,
        }
    }
}

/// The playback row's data: `0:42 ▰▰▰▱▱▱ 9:01`. The pill's width is the summary
/// row's natural width, floored so the bar stays usable — constant for a clip, so
/// the once-a-second refresh never jitters.
#[derive(Clone)]
pub struct InfoProgress {
    pub session: u64,
    pub level: u8,
    /// The playback speed (task #201).
    pub speed: f32,
    pub multiple: bool,
    pub titles: bool,
    pub subtitles: bool,
    /// A song (task #179): no audio-track or subtitle buttons...
    pub song: bool,
    /// ...but a recording's words go on and off with one (task #305).
    pub song_words: bool,
    pub picker: Option<MoviePicker>,
    pub chapters: Option<ChapterBar>,
    /// None for a persistent info line, otherwise the current hold state.
    pub held: Option<bool>,
    pub elapsed: String,
    /// `None` when the container reports no duration (bare track, no right label).
    pub total: Option<String>,
    /// 0..=1 of the bar filled.
    pub fraction: f32,
    /// Playback intent drives the glyph and tooltip through a seek.
    pub show_pause: bool,
    /// Only repaint on a timer while the clock is actually advancing.
    pub playing: bool,
}

/// The first-run **welcome / empty-state** surface (no photos open): centered Open File /
/// Open Folder buttons (each with its keyboard shortcut) over a "or drag and drop here" hint,
/// and the keys that move through files at the bottom — the egui equivalent of the macOS
/// SwiftUI `EmptyStateView` and `NavigationTipsView`.
pub struct WelcomePanel {
    /// The keyboard shortcut hint for Open File (e.g. `O`), or empty if unbound.
    pub file_key: String,
    /// The keyboard shortcut hint for Open Folder (e.g. `⇧O` / `Shift+O`), or empty.
    pub folder_key: String,
    /// The keys for Next and Previous (e.g. `Space`), or empty.
    pub next_key: String,
    pub prev_key: String,
    /// A message is on screen. It takes the place of the keys at the bottom until it goes.
    pub message_up: bool,
    /// Browse is part of the app: its button takes Open Folder's place (the owner, 2026-12-29: "if we're trying to help a
    /// noob out, the browser is something they definitely need to be able to open").
    pub browse_key: Option<String>,
    /// It's open, and the button closes it ("so that it's very obvious you can toggle it", the same day).
    pub browse_open: bool,
    /// Browse is part of the app: Open Folder is in the File menu only, while Browse is open too, as on the Mac.
    pub browse: bool,
    /// Files dropped on the window arrive: on Windows and with X11, not yet on Wayland (task #375). Without that, the
    /// screen doesn't offer it.
    pub drops: bool,
}

/// Open Folder beside Browse Files as well, should the owner want it back.
const WELCOME_OPEN_FOLDER_TOO: bool = false;

/// The **play hint** (bottom-center, above the info line): a `[icon] Play [P]` button that
/// flashes when you settle on a motion item — the egui skin of the SwiftUI `PlayHintView`,
/// reusing the welcome button design. The shell owns the flash/fade timing (`alpha`).
#[derive(Clone)]
pub struct PlayHintFrame {
    /// `1` = Live Photo (livephoto glyph), `2` = animation (play ▶), `4` = a 3D model (360°,
    /// reads *Spin*), `5` = the persistent main feature button. Archive doors
    /// have their own card (task #105).
    pub kind: u8,
    /// The keyboard shortcut hint for play/pause (e.g. `P`).
    pub shortcut: String,
    pub browse: Option<(String, String)>,
    /// The current fade opacity (0–1) — the shell animates the flash/hold/fade-out.
    pub alpha: f32,
}

/// The ambient folder-scan pill (top-center): a spinner, `Scanning <Name>` + `<N> found`,
/// the sub-folder currently being walked, and a **Cancel** button — the egui equivalent of
/// the macOS SwiftUI `ScanPillView`. Shown while a directory scan streams the deck in.
pub struct ScanPill {
    /// Another drive is still being asked what there is to open: `Opening <name>`, without a count.
    pub opening: bool,
    /// The scanned root's display name (the pill heading: `Scanning <name>`).
    pub name: String,
    /// Images found so far (the browsable deck length).
    pub found: usize,
    /// The sub-folder currently being walked (blank while it's just the root).
    pub current: String,
}

/// The card for a file that can't be shown (task #127), or not yet: a locked PDF. The egui skin
/// of the SwiftUI `DecodeErrorView`, with the same titles.
pub struct FailureCard {
    pub name: String,
    /// The cleaned reason, shown under the name.
    pub reason: String,
    /// Not an error: a valid file with nothing to show. Drawn as a note, with this title.
    pub note: Option<&'static str>,
    /// The card's title, if nothing better is known.
    pub says: &'static str,
    /// A locked PDF, in a folder or an archive: the Unlock button, with this shortcut hint.
    pub unlock: Option<String>,
    /// A video Windows can't decode without a Microsoft Store extension: the Store page
    /// its button opens, and the Play shortcut (which offers the same page).
    pub store: Option<(String, String)>,
}

impl FailureCard {
    fn snapshot(core: &AppCore) -> Option<Self> {
        core.failure_presented().then(|| FailureCard {
            name: core.current_file_name(),
            reason: core.current_decode_error(),
            note: core
                .current_nothing_to_show()
                .then(|| core.current_note_title()),
            says: core.current_failure_title(),
            unlock: (core.locked_pdf_presented() && core.play_hint_kind() == 3)
                .then(|| core.shortcut_for(Action::PlayPause)),
            store: core
                .current_store_codec()
                .map(|c| (c.store_url(), core.shortcut_for(Action::PlayPause))),
        })
    }

    fn title(&self) -> &'static str {
        if self.store.is_some() {
            return "Video Codec Needed";
        }
        match self.unlock {
            Some(_) => "Locked PDF",
            None => self.says,
        }
    }
}

/// A pure snapshot of whichever rich panels are open — copied out of the core so the
/// egui build closure borrows none of it.
pub struct PanelFrame {
    pub help: Option<HelpPanel>,
    pub inspector: Option<InspectorFrame>,
    /// Export mode's panel (task #89) — in the Inspector's slot; the core shows one or the
    /// other, never both.
    pub export: Option<ExportPanel>,
    pub tree: Option<TreeFrame>,
    pub info: Option<InfoLine>,
    /// The date going by while someone moves fast (task #274), in the info line's place. Shell-owned
    /// (it writes the date as the system does, and fades it), so `snapshot` leaves it `None`.
    pub date: Option<DatePill>,
    /// The folder-scan pill, when a directory scan is streaming in. Owned by the shell
    /// (scan state lives in `App::dir_scan`, not the core), so `snapshot` leaves it `None`
    /// and the shell fills it in `render_overlay_frame`.
    pub scan: Option<ScanPill>,
    pub disc_notice: Option<(u64, &'static str)>,
    /// The welcome / empty-state surface, when no photos are open.
    pub welcome: Option<WelcomePanel>,
    /// The play hint (motion items). Shell-owned (flash/fade timing lives in the shell), so
    /// `snapshot` leaves it `None` and the shell fills it in `render_overlay_frame`.
    pub play_hint: Option<PlayHintFrame>,
    /// The card for a file that can't be shown: all there is on screen for that item.
    pub failure: Option<FailureCard>,
    /// Why there's no text on a text file's page (task #173). Shell-owned, as the page is, so `snapshot` leaves it `None`.
    pub text_trouble: Option<(&'static str, &'static str)>,
    /// The field to look for words in it. Shell-owned as well.
    pub text_find: Option<text_over::FindField>,
    /// The switch between a file's picture or page and its source, and how far it has come or gone. The shell knows when it's there.
    pub sides: Option<sides::SideSwitch>,
    pub sides_fade: f32,
    /// The book's page is a photo, and these are its arrows.
    pub book: Option<book_bar::BookBar>,
    /// Its contents, in the left pane. And whether it has any, for the tab beside the others.
    pub contents: Option<blaze_app_core::app_core_impl::book_contents::BookContents>,
    /// The photo on screen is selected (task #259).
    pub selected: bool,
    /// How many are selected, while the count leads to them (task #283).
    pub selected_count: Option<Count>,
    /// The archive **door card** (task #105), when a door is presented. A door's frame is a
    /// 1×1 transparent sentinel, so this is the entire on-screen presence of an archive.
    pub door: Option<blaze_app_core::app_core::DoorCard>,
    /// A selected file that Blaze can't show (task #452). It covers what's in the viewer. Shell-owned, as the system is asked about the file's ending.
    pub other: Option<other_card::Shown>,
    /// A song's waveform (task #179): content, like the door card, drawn below every panel.
    pub waveform: Option<WaveformPanel>,
    /// A tracker module's notes, in place of its card while it plays (task #294).
    pub notes: Option<module_notes::NotesPanel>,
    /// A song without a cover (task #179): its card, where the cover would be.
    pub song: Option<SongPanel>,
    /// What a recording says, between its cover and its waveform (task #305).
    pub song_words: Option<blaze_app_core::app_core_impl::song_words::SongWords>,
    pub dark: bool,
    /// The panel surface alpha (0–255), from Settings ▸ Appearance ▸ *Panel opacity*, by
    /// [`opacity_to_alpha`].
    pub panel_alpha: u8,
    /// Top strip (logical px) reserved by an in-client menu bar that the top-anchored panels
    /// must clear — the Linux egui menu bar ([`menu_bar`]). Shell-owned (menu visibility lives
    /// in the shell), so `snapshot` leaves it `0.0` and the shell fills it in
    /// `render_overlay_frame`. `0.0` on Windows/macOS (their menu is OS chrome, not in-client).
    pub top_inset: f32,
    /// The room at the left the panels there leave, in points: Browse's, while it's open (task #260). The folder tree
    /// and Thumbnails lie over the picture's part of the window, beside it and never behind it. Shell-owned like
    /// `top_inset`.
    pub left_inset: f32,
    /// Show/hide fade ramps (0..=1) for the tree and Inspector — shell-owned like
    /// the info line's `fade` (the shell retains the last frame for the out leg).
    pub tree_fade: f32,
    pub inspector_fade: f32,
    /// The live left-pane width (Folders / Thumbnails), user-resizable via the shared drag
    /// handle (task #83). Shell-owned (`App::tree_width`), so `snapshot` seeds it with the
    /// default and the shell overrides it in `render_overlay_frame`.
    pub pane_width: f32,
    /// The live Inspector width, user-resizable via the drag handle on its left edge (task #83).
    /// Shell-owned (`App::inspector_width`); `snapshot` seeds the default and the shell overrides.
    pub inspector_width: f32,
}

impl PanelFrame {
    /// A card covers what's in the viewer, and then nothing that belongs to that is drawn. What's drawn later could be above the card, as both are on the same level.
    pub fn cover(&mut self, card: other_card::Shown) {
        (
            self.door,
            self.song,
            self.song_words,
            self.waveform,
            self.notes,
        ) = Default::default();
        (self.book, self.sides, self.text_find, self.text_trouble) = Default::default();
        (self.failure, self.play_hint, self.info, self.date) = Default::default();
        self.selected = false;
        self.other = Some(card);
    }

    pub fn snapshot(core: &AppCore) -> Self {
        let help = core.help_panel_visible().then(|| core.help_panel());
        let inspector = core.inspector_panel_visible().then(|| {
            let snapshot = core.inspector_snapshot();
            // Following the heard sentence is the shell's to say; it fills that in.
            let transcript = match &snapshot {
                InspectorSnapshot::Transcript(panel) => {
                    Some(transcript::TranscriptView::of(core, panel.clone(), true))
                }
                _ => None,
            };
            InspectorFrame {
                guide: core.context_guide(),
                tab: core.inspector_tab(),
                tabs: core.inspector_tabs(),
                snapshot,
                transcript,
            }
        });
        // The folder tree has two data sources, mirroring the macOS FFI (`tree_refresh`): a
        // disk deck uses the Finder-style `FsTree`; an archive/empty deck falls back to the
        // v1 `folder_tree_panel` the core still derives. The winit skin previously read only
        // `fs_tree_rows()` (disk-only), so archive decks showed an empty panel (task #66).
        let tree = core.tree_panel_visible().then(|| {
            if core.tree_is_fs() {
                TreeFrame {
                    rows: core.fs_tree_rows(),
                    parent_name: core.fs_tree_parent_name(),
                    archive: Vec::new(),
                    tabs: core.native_thumbs,
                    book: core.book_has_contents(),
                }
            } else {
                TreeFrame {
                    rows: Default::default(),
                    parent_name: None,
                    archive: core
                        .folder_tree_panel
                        .as_ref()
                        .map(archive_tree_rows)
                        .unwrap_or_default(),
                    tabs: core.native_thumbs,
                    book: core.book_has_contents(),
                }
            }
        });
        let info = core
            .info_line_snapshot()
            .map(|(main, codec, is_live, is_animated)| InfoLine {
                main,
                codec,
                is_live,
                is_animated,
                is_audio: core.info_line_is_audio(),
                align: core.settings.info_line_align,
                progress: core.video_progress_row().map(|r| InfoProgress {
                    session: bar_session(core),
                    level: core.movie_level(),
                    speed: core.playback_speed(),
                    multiple: core.source.len() > 1,
                    titles: core.disc_menu_id() != 0,
                    subtitles: core.subtitles_on(),
                    picker: None,
                    song: core.audio_bar().is_some(),
                    song_words: core.audio_bar().is_some() && core.offers_song_words(),
                    chapters: core.session_chapters().map(|(marks, duration)| ChapterBar {
                        marks,
                        duration,
                        previous: core.chapter_destination(false).is_some(),
                        next: core.chapter_destination(true).is_some(),
                    }),
                    held: core
                        .video_osd
                        .map(|osd| osd == blaze_app_core::app_core::VideoOsd::Held),
                    elapsed: r.elapsed,
                    total: r.total,
                    fraction: r.fraction,
                    show_pause: core
                        .audio_bar()
                        .map_or_else(|| core.video_shows_pause(), |b| b.shows_pause),
                    playing: core.video_playing(),
                }),
                fade: 1.0,
            });
        let welcome = core.open_panel_visible().then(|| WelcomePanel {
            file_key: core.shortcut_for(Action::OpenFile),
            folder_key: core.shortcut_for(Action::OpenFolder),
            next_key: core.shortcut_for(Action::Next),
            prev_key: core.shortcut_for(Action::Prev),
            message_up: core.toast.is_some(),
            browse_key: (crate::browse_pane::kind().is_some())
                .then(|| core.shortcut_for(Action::Browse)),
            browse_open: core.browse_visible(),
            drops: true,
            browse: crate::browse_pane::kind().is_some(),
        });
        PanelFrame {
            help,
            inspector,
            export: core.export_panel_visible().then(|| core.export_panel()),
            tree,
            info,
            date: None,
            // Scan state is shell-owned; the shell sets this in `render_overlay_frame`.
            scan: None,
            disc_notice: core.disc_notice(),
            welcome,
            // Shell-owned (fade timing); the shell sets this in `render_overlay_frame`.
            play_hint: None,
            failure: FailureCard::snapshot(core),
            text_trouble: None,
            text_find: None,
            sides: None,
            sides_fade: 1.0,
            book: book_bar::BookBar::of(core),
            contents: (core.book_contents_shown())
                .then(|| core.book_contents())
                .flatten(),
            selected: core.selected_here(),
            selected_count: Count::snapshot(core),
            door: core.door_card(),
            other: None,
            notes: module_notes::NotesPanel::of(core),
            waveform: WaveformPanel::of(core),
            song_words: core.song_words().filter(|w| !w.lines.is_empty()),
            song: core.song_card().map(|card| {
                let (height, bottom) = core.song_card_room();
                SongPanel {
                    card: card.clone(),
                    height,
                    bottom,
                }
            }),
            dark: core.hud_dark,
            panel_alpha: opacity_to_alpha(core.settings.panel_opacity, core.hud_dark),
            // Shell-owned (menu-bar visibility lives in the shell); set in render_overlay_frame.
            top_inset: 0.0,
            left_inset: 0.0,
            // Shell-owned fade ramps; set in render_overlay_frame.
            tree_fade: 1.0,
            inspector_fade: 1.0,
            // Shell-owned live width (`App::tree_width`); seeded with the default here.
            pane_width: TREE_WIDTH,
            // Shell-owned live width (`App::inspector_width`); seeded with the default here.
            inspector_width: INSPECTOR_WIDTH,
        }
    }
}

/// Map *Panel opacity* (0–100) to a 0–255 alpha.
///
/// The panels are blended in linear light, where a white photo gets much further through a dark panel
/// than the number says: a plain 90% comes out as light over white as 75% does in a drawing program,
/// and the names in Details fall to a contrast of 3:1 (#325). So a dark panel gets the alpha that makes
/// it look as solid over white as its number. A light panel over a black photo errs the other way,
/// towards solid, so it keeps the plain number.
pub(crate) fn opacity_to_alpha(opacity: u8, dark: bool) -> u8 {
    let opacity = f32::from(opacity.min(100)) / 100.0;
    let alpha = if dark {
        let surface = egui::Rgba::from(panel_surface_of(true)).r();
        let encoded = f32::from(panel_surface_of(true).r()) / 255.0;
        let seen = egui::ecolor::linear_from_gamma(encoded * opacity + 1.0 - opacity);
        (1.0 - seen) / (1.0 - surface)
    } else {
        opacity
    };
    (alpha * 255.0).round() as u8
}

/// The palette for whatever lies over a photo. In the dark theme the small gray text is lighter than
/// in a dialog, whose background is always solid: over a white photo it has to stand out as well (#325).
pub(crate) fn panel_palette(dark: bool) -> Palette {
    let p = Palette::new(dark);
    let text_secondary = if dark {
        panel_secondary(&p)
    } else {
        p.text_secondary
    };
    Palette {
        text_secondary,
        ..p
    }
}

/// The movie bar holds controls and white text over moving pictures, which can be as
/// bright as the text itself (white or saturated frames), so it is never lighter than
/// this, whatever the Panel opacity setting. The plain info line keeps the setting.
const MOVIE_BAR_MIN_OPACITY: u8 = 88;

fn info_alpha(alpha: u8, movie_bar: bool, dark: bool) -> u8 {
    if movie_bar {
        alpha.max(opacity_to_alpha(MOVIE_BAR_MIN_OPACITY, dark))
    } else {
        alpha
    }
}

/// The photo's part of the window: the window less Browse at the left and an in-client menu bar at the top. Everything
/// about the photo is placed against this, never against the whole window (JD, 2026-12-31: the scan pill was half under
/// Browse, and it wasn't the first of its kind). `every_panel_stays_in_the_photos_part_of_the_window` keeps it so.
pub(crate) fn photo_area(screen: egui::Rect, frame: &PanelFrame) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(
            (screen.left() + frame.left_inset).min(screen.right()),
            (screen.top() + frame.top_inset).min(screen.bottom()),
        ),
        screen.right_bottom(),
    )
}

/// An anchored area's offset for `align` in the photo's part of the window, `offset` from that edge or middle: egui
/// anchors to the whole window, so the difference between the two goes on top.
pub(crate) fn in_photo(
    ctx: &egui::Context,
    photo: egui::Rect,
    align: Align2,
    offset: egui::Vec2,
) -> egui::Vec2 {
    let screen = ctx.screen_rect();
    let along = |a: egui::Align, (s0, s1): (f32, f32), (p0, p1): (f32, f32)| match a {
        egui::Align::Min => p0 - s0,
        egui::Align::Center => (p0 + p1 - s0 - s1) / 2.0,
        egui::Align::Max => p1 - s1,
    };
    offset
        + egui::vec2(
            along(
                align.x(),
                (screen.left(), screen.right()),
                (photo.left(), photo.right()),
            ),
            along(
                align.y(),
                (screen.top(), screen.bottom()),
                (photo.top(), photo.bottom()),
            ),
        )
}

/// Where the info line and the date going by start, `w` wide, in the photo's part of the window. One rule for both, and
/// for the panels that clear them.
pub(crate) fn pill_left(photo: egui::Rect, align: InfoLineAlign, w: f32) -> f32 {
    match align {
        InfoLineAlign::Left => photo.left() + EDGE,
        InfoLineAlign::Center => (photo.center().x - w / 2.0).max(photo.left()),
        InfoLineAlign::Right => (photo.right() - EDGE - w).max(photo.left()),
    }
}

/// Lay out the open panels into `ctx`, collecting interactions into `actions`.
pub fn build(
    ctx: &egui::Context,
    frame: &PanelFrame,
    actions: &mut Vec<PanelAction>,
) -> Option<blaze_app_core::subtitle_engine::MovieBar> {
    let p = panel_palette(frame.dark);
    let alpha = frame.panel_alpha;
    let screen = ctx.screen_rect();
    let photo = photo_area(screen, frame);
    // The info readout's bottom footprint `(x0, x1, height)` — panels above it that overlap
    // its horizontal span **duck** (shrink their height) so they never cover it.
    let info_size = frame
        .info
        .as_ref()
        .map(|info| (info_pill_size(ctx, info), info.align));
    // The date going by stands in the same place (task #274). While one fades into the other,
    // the panels clear the taller.
    let date_size = frame
        .date
        .as_ref()
        .map(|date| (date_pill::size(ctx, &date.example), date.align));
    let pill = match (info_size, date_size) {
        (Some(a), Some(b)) => Some(if (b.0).1 > (a.0).1 { b } else { a }),
        (a, b) => a.or(b),
    };
    let info_span = pill.map(|((w, h), align)| {
        let x0 = pill_left(photo, align, w);
        (x0, x0 + w, h)
    });
    // How much a panel spanning `[px0, px1]` must yield to clear the info line: the pill height
    // plus an `EDGE` gap — so the space between the panel and the line matches the line's own
    // `EDGE` inset from the viewport bottom. Only when the spans overlap (a small horizontal
    // tolerance); opposite-side panels don't move.
    let duck = |px0: f32, px1: f32| -> f32 {
        info_span.map_or(0.0, |(lx0, lx1, h)| {
            let touch = 6.0; // horizontal overlap tolerance
            if px0 < lx1 + touch && lx0 < px1 + touch {
                h + EDGE
            } else {
                0.0
            }
        })
    };

    // The archive door card (task #105) is **content chrome**: it stands in for the photo
    // that isn't there, so it draws first — above the (empty) canvas, below every real
    // panel, which then overlaps it exactly as it would overlap a photo. Centred in the
    // **whole window** (minus the top toolbar inset), never in the space between open side
    // panels: centring in that gap drifts the card toward the narrower panel, which reads as
    // off (owner, 2026-07-17). If a wide panel on a narrow window ever overlaps it, the panel
    // draws on top — a rare, graceful collision, preferred to a permanently off-centre card.
    // Browse is not such a panel: it takes its width from the picture, which is fitted beside
    // it, so the card (and a song's card and waveform) is centred where the picture would be
    // (owner, 2026-12-30: the archive's card sat half under Browse).
    let content = photo;
    if let Some(card) = &frame.door {
        door_card(ctx, &p, alpha, content, card, actions);
    } else {
        diz::forget(ctx);
    }
    // Over whatever is in the viewer, and below the panels.
    if let Some(other) = &frame.other {
        other_card::show(ctx, &p, alpha, content, other, actions);
    }
    // A song's card and waveform are its content too (task #179).
    if let Some(notes) = &frame.notes {
        module_notes::module_notes(ctx, &p, alpha, content, notes);
    } else if let Some(song) = &frame.song {
        song_card(ctx, &p, alpha, content, song);
    }
    if let Some(wave) = &frame.waveform {
        waveform::waveform(ctx, &p, alpha, content, wave);
        waveform::waveform_tools(ctx, &p, content, wave, actions);
    }
    if let Some(words) = &frame.song_words {
        song_words(ctx, &p, content, words);
    }
    if let Some(card) = &frame.failure {
        failure_card(ctx, &p, alpha, content, card, actions);
    }
    if let Some(said) = frame.text_trouble {
        text_over::trouble(ctx, frame.dark, content, said);
    }
    if frame.selected || frame.selected_count.is_some() {
        let beside = match (&frame.inspector, &frame.export) {
            (Some(_), _) => frame.inspector_width + EDGE / 2.0,
            (None, Some(_)) => EXPORT_WIDTH + EDGE / 2.0,
            (None, None) => 0.0,
        };
        let count = frame.selected_count.as_ref();
        selection::corner(
            ctx,
            &p,
            alpha,
            (photo, beside),
            frame.selected,
            count,
            actions,
        );
    }
    let mut corner = egui::pos2(photo.right() - EDGE / 2.0, photo.top() + EDGE / 2.0);
    if frame.inspector.is_some() {
        corner.x -= frame.inspector_width + EDGE;
    }
    let left = match frame.tree {
        Some(_) => photo.left() + EDGE + frame.pane_width,
        None => photo.left(),
    };
    if let Some(it) = &frame.book {
        book_bar::bar(ctx, photo, it, actions);
    }
    if let Some(switch) = &frame.sides {
        let right = match frame.text_find {
            Some(_) => text_over::find_begins(left, corner.x),
            None => corner.x + EDGE / 2.0,
        };
        let room = sides::Room {
            photo,
            free: egui::Rangef::new(left, right),
            beside_find: frame.text_find.is_some(),
        };
        let strength = (alpha, frame.sides_fade);
        sides::switch(ctx, &p, strength, &room, switch, actions);
    }
    if let Some(field) = &frame.text_find {
        if frame.selected || frame.selected_count.is_some() {
            corner.y += selection::HEIGHT + EDGE;
        }
        text_over::find(ctx, &p, alpha, (left, corner), field, actions);
    }
    if let Some(info) = &frame.info {
        info_line(ctx, &p, alpha, photo, info, actions);
    }
    if let Some(date) = &frame.date {
        date_pill::draw(ctx, &p, alpha, photo, date);
    }
    // The play hint rides the bottom-center, `EDGE` above the info line (or `EDGE` off the
    // bottom when the line is hidden), sharing the toast's spot (SwiftUI parity).
    if let Some(ph) = frame.play_hint.as_ref().filter(|_| frame.failure.is_none()) {
        let info_h = info_span.map_or(0.0, |(_, _, h)| h);
        play_hint_panel(ctx, &p, alpha, (photo, info_h), ph, actions);
    }
    // The tree (top-left) and Inspector (top-right) can coexist; Help (centered) is
    // topmost — draw it last so it sits above the others (SwiftUI z-order).
    if let Some(tree) = &frame.tree {
        let r = duck(photo.left() + EDGE, photo.left() + EDGE + frame.pane_width);
        tree_panel(
            ctx,
            &p,
            alpha,
            photo,
            r,
            tree,
            frame.pane_width,
            frame.tree_fade,
            actions,
        );
    }
    if let Some(it) = &frame.contents {
        let r = duck(photo.left() + EDGE, photo.left() + EDGE + frame.pane_width);
        let size = (frame.pane_width, 1.0);
        contents::panel(ctx, &p, alpha, (photo, r), it, size, actions);
    }
    if let Some(insp) = &frame.inspector {
        let r = duck(
            photo.right() - EDGE - frame.inspector_width,
            photo.right() - EDGE,
        );
        inspector_panel(
            ctx,
            &p,
            alpha,
            photo,
            r,
            insp,
            frame.inspector_width,
            frame.inspector_fade,
            actions,
        );
    }
    if let Some(ex) = &frame.export {
        let r = duck(photo.right() - EDGE - EXPORT_WIDTH, photo.right() - EDGE);
        export_panel(ctx, &p, alpha, photo, r, ex, actions);
    }
    // The scan pill rides the top-center, above the corner panels but below Help
    // (SwiftUI z-order) — drawn before Help so Help composites over it.
    if let Some(scan) = &frame.scan {
        scan_pill(ctx, &p, alpha, photo, scan, actions);
    } else if let (Some((id, reason)), None) = (frame.disc_notice, &frame.help) {
        sdf_panel(
            ctx,
            &p,
            alpha,
            "blaze_disc_notice",
            Align2::CENTER_TOP,
            in_photo(ctx, photo, Align2::CENTER_TOP, egui::vec2(0., EDGE)),
            f32::INFINITY,
            SCAN_RADIUS,
            egui::Margin::symmetric(SCAN_PAD_H, SCAN_PAD_V),
            1.,
            |ui| {
                ui.set_max_width((photo.width() - 2. * (EDGE + SCAN_PAD_H)).max(120.));
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(reason).color(p.text));
                    if blaze_ui::primary_button(ui, &p, "Browse Clips").clicked() {
                        actions.push(PanelAction::DiscNotice { id, browse: true });
                    }
                    if blaze_ui::secondary_button(ui, "Dismiss").clicked() {
                        actions.push(PanelAction::DiscNotice { id, browse: false });
                    }
                });
            },
        );
    }
    // The welcome screen (empty deck). Help takes the center when up, so hide it then
    // (mirrors the SwiftUI `openPanelVisible && !helpVisible`).
    if let (Some(welcome), None) = (&frame.welcome, &frame.help) {
        welcome_panel(ctx, &p, welcome, photo, actions);
    }
    if let Some(help) = &frame.help {
        let middle = photo.center().x;
        let r = duck(middle - HELP_WIDTH / 2.0, middle + HELP_WIDTH / 2.0);
        help_panel(ctx, &p, alpha, (photo, r), help, actions);
    }
    frame.info.as_ref()?.progress.as_ref()?;
    info_span.map(
        |(left, right, h)| blaze_app_core::subtitle_engine::MovieBar {
            left,
            right,
            inset: h + EDGE + 8.,
        },
    )
}

/// Fixed **logical** height of the windowed menu bar. The shell reserves this many
/// (DPI-scaled) pixels at the top of the photo via the renderer's `content_insets`, so the
/// image fits + centers *below* the bar instead of under it. Kept in lockstep with the
/// `exact_height` in [`menu_bar`] — they must match or the photo gaps/overlaps the bar.
#[cfg(all(unix, not(target_os = "macos")))]
pub const MENU_BAR_H: f32 = 30.0;

/// Draw the windowed **menu bar** — the Linux egui stand-in for the native muda bar, which
/// can't attach to winit's non-GTK window (see [`crate::menu::menu_bar_spec`]). A full-width
/// top strip of drop-down menus; a click pushes [`PanelAction::Menu`], which the shell
/// dispatches through the same `App::dispatch_menu` the native bar uses. Windowed mode only —
/// the shell omits it in the chrome-free fullscreen speed mode. A fixed-height
/// [`egui::TopBottomPanel`] so its height is deterministic ([`MENU_BAR_H`]) and the photo
/// inset the shell reserves matches it exactly.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn menu_bar(
    ctx: &egui::Context,
    dark: bool,
    alpha: u8,
    groups: &[crate::menu::MenuGroup],
    nav: &mut crate::menu::MenuNav,
    actions: &mut Vec<PanelAction>,
) {
    let p = Palette::new(dark);
    let base = panel_surface(&p);
    // A menu bar wants to stay legible, so floor the surface alpha well above the panel setting.
    let bg = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha.max(238));
    let font = egui::FontId::proportional(MENU_FONT);
    // Left x of each title, captured while laying the bar out — the dropdown anchors here.
    let mut title_x: Vec<f32> = Vec::with_capacity(groups.len());
    egui::TopBottomPanel::top("blaze_menu_bar")
        .exact_height(MENU_BAR_H)
        .show_separator_line(false)
        .frame(
            egui::Frame::none()
                .fill(bg)
                .inner_margin(egui::Margin::symmetric(6.0, 0.0)),
        )
        .show(ctx, |ui| {
            blaze_ui::apply_to_ui(ui, dark);
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (i, group) in groups.iter().enumerate() {
                    let w = text_width(ui, group.title, &font) + 2.0 * MENU_TITLE_PAD;
                    let (rect, resp) = ui
                        .allocate_exact_size(egui::vec2(w, MENU_BAR_H - 6.0), egui::Sense::click());
                    title_x.push(rect.left());
                    if resp.clicked() {
                        // Click toggles; opening by mouse leaves no row preselected.
                        nav.open = (nav.open != Some(i)).then_some(i);
                        nav.sel = None;
                    } else if resp.hovered() && nav.open.is_some() && nav.open != Some(i) {
                        // Native menus glide: with any dropdown open, hovering another
                        // title switches to it.
                        nav.open = Some(i);
                        nav.sel = None;
                    }
                    let open = nav.open == Some(i);
                    if open {
                        ui.painter().rect_filled(rect, 5.0, p.accent);
                    } else if resp.hovered() {
                        ui.painter()
                            .rect_filled(rect, 5.0, p.text_secondary.gamma_multiply(0.18));
                    }
                    let col = if open { Color32::WHITE } else { p.text };
                    let g = galley(ui, group.title, font.clone(), col, f32::INFINITY);
                    let tx = rect.left() + MENU_TITLE_PAD;
                    paint_vtext(ui, tx, rect.center().y, &g);
                    // GTK-style: holding Alt reveals the mnemonic underline (Alt+F → File).
                    if nav.alt_hint {
                        if let Some(first) = group.title.get(0..1) {
                            let fw = text_width(ui, first, &font);
                            let y = (rect.center().y + g.size().y / 2.0).round() + 0.5;
                            ui.painter()
                                .hline(tx..=(tx + fw), y, egui::Stroke::new(1.0_f32, col));
                        }
                    }
                }
            });
        });
    // The open dropdown, anchored under its title. Drawn by us (not egui's menu state)
    // so the keyboard — Alt+mnemonics, arrows, Enter, Esc — can drive it (`MenuNav`).
    if let Some(gi) = nav.open {
        let (Some(group), Some(&x)) = (groups.get(gi), title_x.get(gi)) else {
            nav.open = None;
            return;
        };
        let mut fired: Option<crate::menu::MenuAction> = None;
        let dd_rect = menu_dropdown(ctx, dark, x, group, &mut nav.sel, &mut fired);
        if let Some(action) = fired {
            actions.push(PanelAction::Menu(action));
            nav.open = None;
            nav.sel = None;
        } else {
            // A click below the bar and outside the dropdown closes it (clicks on the
            // bar toggle/switch above; clicks the photo would get are swallowed by the
            // shell while a menu is open — native menus eat their closing click).
            let clicked_out = ctx.input(|inp| {
                inp.pointer.any_pressed()
                    && inp
                        .pointer
                        .interact_pos()
                        .is_some_and(|pos| pos.y > MENU_BAR_H && !dd_rect.contains(pos))
            });
            if clicked_out {
                nav.open = None;
                nav.sel = None;
            }
        }
    }
}

// Menu-row metrics (logical px). A real menu layout: a left check gutter, the label, a
// gap, then a right-aligned shortcut — every row the same width so the column lines up.
#[cfg(all(unix, not(target_os = "macos")))]
const MENU_ROW_H: f32 = 25.0;
#[cfg(all(unix, not(target_os = "macos")))]
const MENU_PAD_X: f32 = 10.0;
#[cfg(all(unix, not(target_os = "macos")))]
const MENU_GUTTER: f32 = 18.0; // check column (only reserved when the menu has checkables)
#[cfg(all(unix, not(target_os = "macos")))]
const MENU_GAP: f32 = 18.0; // min space between label and shortcut
#[cfg(all(unix, not(target_os = "macos")))]
const MENU_FONT: f32 = 14.0;
#[cfg(all(unix, not(target_os = "macos")))]
const MENU_TITLE_PAD: f32 = 10.0; // horizontal padding inside a bar title's hover pill
#[cfg(all(unix, not(target_os = "macos")))]
const MENU_SEP_H: f32 = 7.0; // separator row height (matches `menu_separator`)

/// Render one menu's rows into an open dropdown `ui`. Rows are drawn by hand (not egui
/// `Button`s, which carry the card fill + center the text) so the menu looks like a menu:
/// left-aligned labels over a shared check gutter, dimmed right-aligned shortcuts, an
/// accent hover bar, disabled items greyed. The dropdown is pre-sized to its widest row so
/// the shortcut column is flush.
#[cfg(all(unix, not(target_os = "macos")))]
fn menu_group(
    ui: &mut egui::Ui,
    p: &Palette,
    group: &crate::menu::MenuGroup,
    sel: &mut Option<usize>,
    fired: &mut Option<crate::menu::MenuAction>,
) {
    use crate::menu::MenuRow;
    let font = egui::FontId::proportional(MENU_FONT);
    let (gutter, want_w) = menu_layout(ui, group, &font);
    // Pin the width exactly (min == max) so the popup is content-tight, not stretched to
    // egui's default popup width — and so the unconstrained preview Area sizes the same.
    ui.set_min_width(want_w);
    ui.set_max_width(want_w);
    // The pointer only steals the selection while it's actually moving — a resting
    // cursor must not pin the highlight against the arrow keys (GTK behavior).
    let mouse_moving = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);

    for (idx, row) in group.items.iter().enumerate() {
        match row {
            MenuRow::Separator => menu_separator(ui, p),
            MenuRow::Item {
                action,
                label,
                shortcut,
                enabled,
                checked,
            } => {
                let top = ui.cursor().min;
                let (clicked, hovered) = menu_item(
                    ui,
                    p,
                    &font,
                    gutter,
                    label,
                    shortcut,
                    *enabled,
                    *checked,
                    *sel == Some(idx),
                );
                if hovered && mouse_moving {
                    *sel = Some(idx);
                } else if *sel == Some(idx) && ui.input(|i| !i.pointer.is_moving()) {
                    // The arrow keys may have gone to a row that isn't in view. Nothing moves for one that is.
                    let row = egui::Rect::from_min_size(top, egui::vec2(want_w, MENU_ROW_H));
                    if !ui.clip_rect().contains_rect(row)
                        && ui.input(|i| i.raw_scroll_delta.y == 0.0)
                    {
                        ui.scroll_to_rect(row, None);
                    }
                }
                if clicked {
                    *fired = Some(*action);
                }
            }
        }
    }
}

/// Width of `s` laid out in `font`, for sizing the menu to its content.
#[cfg(all(unix, not(target_os = "macos")))]
fn text_width(ui: &egui::Ui, s: &str, font: &egui::FontId) -> f32 {
    ui.fonts(|f| {
        f.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE)
            .size()
            .x
    })
}

/// `(check-gutter width, total menu width)` for `group`: the gutter is only reserved when
/// the menu has checkable items (check-free menus stay tight), and the width is the widest
/// row — `[pad][gutter][label]···gap···[shortcut][pad]`. Shared by the live menu and the
/// `--egui-shot` preview so they size identically.
#[cfg(all(unix, not(target_os = "macos")))]
fn menu_layout(ui: &egui::Ui, group: &crate::menu::MenuGroup, font: &egui::FontId) -> (f32, f32) {
    use crate::menu::MenuRow;
    let gutter = if group.items.iter().any(|r| {
        matches!(
            r,
            MenuRow::Item {
                checked: Some(_),
                ..
            }
        )
    }) {
        MENU_GUTTER
    } else {
        0.0
    };
    let mut want_w = 120.0f32;
    for row in &group.items {
        if let MenuRow::Item {
            label, shortcut, ..
        } = row
        {
            let base = MENU_PAD_X + gutter + text_width(ui, label, font);
            let w = if shortcut.is_empty() {
                base + MENU_PAD_X
            } else {
                base + MENU_GAP + text_width(ui, shortcut, font) + MENU_PAD_X
            };
            want_w = want_w.max(w);
        }
    }
    (gutter, want_w)
}

/// One drop-down row. Returns `(clicked, hovered)`. The highlight follows `selected` —
/// the one [`crate::menu::MenuNav::sel`] state both the pointer and the arrow keys move —
/// so mouse and keyboard can never show two competing highlights. Text is placed with
/// [`paint_vtext`] (the capital-height centering the panels use) so the ink sits on the row
/// centerline — egui's raw `Align2::CENTER` reads high with these fonts.
#[cfg(all(unix, not(target_os = "macos")))]
#[allow(clippy::too_many_arguments)]
fn menu_item(
    ui: &mut egui::Ui,
    p: &Palette,
    font: &egui::FontId,
    gutter: f32,
    label: &str,
    shortcut: &str,
    enabled: bool,
    checked: Option<bool>,
    selected: bool,
) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), MENU_ROW_H),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let hovered = enabled && resp.hovered();
    let lit = enabled && selected;
    // Accent selection bar (inset a hair from the popup edges so it reads as a pill).
    if lit {
        ui.painter()
            .rect_filled(rect.shrink2(egui::vec2(4.0, 1.0)), 5.0, p.accent);
    }
    let text_col = if !enabled {
        p.text_secondary.gamma_multiply(0.55)
    } else if lit {
        Color32::WHITE
    } else {
        p.text
    };
    let short_col = if lit {
        Color32::from_white_alpha(210)
    } else {
        p.text_secondary
    };
    let cy = rect.center().y;
    if checked == Some(true) {
        let g = galley(ui, "\u{2713}", font.clone(), text_col, f32::INFINITY); // ✓
        paint_vtext(
            ui,
            rect.left() + MENU_PAD_X + (gutter - g.size().x) / 2.0,
            cy,
            &g,
        );
    }
    let lg = galley(ui, label, font.clone(), text_col, f32::INFINITY);
    paint_vtext(ui, rect.left() + MENU_PAD_X + gutter, cy, &lg);
    if !shortcut.is_empty() {
        let sg = galley(ui, shortcut, font.clone(), short_col, f32::INFINITY);
        paint_vtext(ui, rect.right() - MENU_PAD_X - sg.size().x, cy, &sg);
    }
    (resp.clicked(), hovered)
}

/// A thin inset divider between menu sections.
#[cfg(all(unix, not(target_os = "macos")))]
fn menu_separator(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 7.0), egui::Sense::hover());
    let y = rect.center().y.round() + 0.5;
    ui.painter().hline(
        (rect.left() + 8.0)..=(rect.right() - 8.0),
        y,
        egui::Stroke::new(1.0_f32, p.text_secondary.gamma_multiply(0.35)),
    );
}

/// Render one menu's drop-down open at `x` in a popup-styled frame — the **live**
/// dropdown ([`menu_bar`] anchors it under the open title) and the `--egui-shot`
/// preview share this. `sel` is the selected row (pointer + arrow keys); a click sets
/// `fired`. Returns the popup rect (for the caller's click-outside-closes test).
#[cfg(all(unix, not(target_os = "macos")))]
fn menu_dropdown(
    ctx: &egui::Context,
    dark: bool,
    x: f32,
    group: &crate::menu::MenuGroup,
    sel: &mut Option<usize>,
    fired: &mut Option<crate::menu::MenuAction>,
) -> egui::Rect {
    use crate::menu::MenuRow;
    let p = Palette::new(dark);
    let surf = panel_surface(&p);
    let font = egui::FontId::proportional(MENU_FONT);
    let top = egui::pos2(x, MENU_BAR_H + 1.0);
    let mut rect = egui::Rect::from_min_size(top, egui::Vec2::ZERO);
    egui::Area::new(egui::Id::new("blaze_menu_dropdown"))
        .order(egui::Order::Foreground)
        .fixed_pos(top)
        .show(ctx, |ui| {
            blaze_ui::apply_to_ui(ui, dark);
            ui.set_opacity(1.0); // menus open instantly — no Area fade-in
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            // Size the box up front (a floating Area is otherwise unconstrained, stretching
            // rows full-width) so `set_min_size` establishes the rect + clip, then paint an
            // opaque rounded background before the rows.
            let (_g, w) = menu_layout(ui, group, &font);
            let n_item = group
                .items
                .iter()
                .filter(|r| matches!(r, MenuRow::Item { .. }))
                .count() as f32;
            let n_sep = group.items.len() as f32 - n_item;
            let all = n_item * MENU_ROW_H + n_sep * MENU_SEP_H + 8.0;
            // A long one scrolls in a low window.
            let h = all.min((ctx.screen_rect().bottom() - top.y - 8.0).max(MENU_ROW_H * 3.0));
            ui.set_min_size(egui::vec2(w, h));
            rect = egui::Rect::from_min_size(top, egui::vec2(w, h));
            ui.painter().rect(
                rect,
                8.0,
                surf,
                egui::Stroke::new(1.0_f32, p.text_secondary.gamma_multiply(0.3)),
            );
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .max_height(h - 8.0)
                .scroll_bar_visibility(match all > h {
                    true => egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                    false => egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                })
                .show(ui, |ui| menu_group(ui, &p, group, sel, fired));
        });
    rect
}

/// Render one menu's drop-down open at `x` — a **dev preview** for `--egui-shot` so the
/// menu can be eyeballed headlessly; not called on the live path (which goes through
/// [`menu_bar`] → [`menu_dropdown`] with real [`crate::menu::MenuNav`] state).
#[cfg(all(unix, not(target_os = "macos")))]
pub fn menu_dropdown_preview(
    ctx: &egui::Context,
    dark: bool,
    x: f32,
    group: &crate::menu::MenuGroup,
) {
    menu_dropdown(ctx, dark, x, group, &mut None, &mut None);
}

// ── Info readout (`i`) ───────────────────────────────────────────────────────

/// The info-pill corner radius (SwiftUI 11).
const INFO_RADIUS: f32 = 11.0;
/// The codec badge's inset from the pill's top/right/bottom so its corners run concentric with
/// the pill's (SwiftUI `inset`).
const INFO_INSET: f32 = 6.0;
/// The pill's leading (and no-badge trailing) padding.
const INFO_PAD: f32 = 11.0;
const INFO_TEXT_SIZE: f32 = 13.5;
const INFO_CODEC_SIZE: f32 = 11.0;
/// The playback row (task #79): time-label size, row gap, bar↔label gap, bar
/// thickness, and the bar-span floor that keeps a short filename's bar usable.
const INFO_TIME_SIZE: f32 = 11.5;
const INFO_ROW_GAP: f32 = 5.0;
const INFO_BAR_GAP: f32 = 7.0;
const INFO_BAR_H: f32 = 4.0;
/// The playback bar's position-knob radius, and how far the click/drag hit band
/// extends above/below the 4 px track (the bar is a scrubber — task #79 follow-up).
const INFO_BAR_KNOB_R: f32 = 4.5;
const INFO_BAR_HIT_PAD: f32 = 6.0;
pub mod book_bar;
mod caption;
mod contents;
mod date_pill;
mod diz;
mod module_notes;
pub mod other_card;
mod playback;
mod selection;
pub mod sides;
pub mod text_over;
pub mod transcript;
mod waveform;
pub use date_pill::DatePill;
#[cfg(all(unix, not(target_os = "macos")))]
pub use playback::picker_popup;
#[cfg(test)]
use playback::PlaybackLayout;
use playback::CONTROL_HEIGHT;
pub use playback::{MoviePicker, PickerKind};
pub use selection::Count;
pub use waveform::WaveformPanel;

fn paint_chapters(
    ui: &egui::Ui,
    p: &Palette,
    pill: egui::Rect,
    bar: egui::Rect,
    chapters: &ChapterBar,
    hover: Option<egui::Pos2>,
) {
    let duration = chapters.duration.as_secs_f64();
    if duration <= 0.0 {
        return;
    }
    let mut last = bar.left();
    for mark in chapters.marks.iter() {
        let x = bar.left() + bar.width() * (mark.start.as_secs_f64() / duration) as f32;
        if x - last >= 4. && x <= bar.right() - 4. {
            ui.painter().vline(
                x,
                bar.top() - 2.0..=bar.bottom() + 2.0,
                Stroke::new(1.25_f32, p.text),
            );
            last = x;
        }
    }
    let Some(pos) = hover else { return };
    let fraction = ((pos.x - bar.left()) / bar.width()).clamp(0., 1.);
    let t = std::time::Duration::from_secs_f64(duration * f64::from(fraction));
    let stamp =
        blaze_app_core::video::format_video_duration(std::time::Duration::from_secs(t.as_secs()));
    let text = match blaze_decode::chapters::at(&chapters.marks, t) {
        None => stamp,
        Some(i) => {
            let title = &chapters.marks[i].title;
            let label = if title.is_empty() {
                format!("Chapter {}", i + 1)
            } else {
                title.clone()
            };
            format!("{label}\n{stamp}")
        }
    };
    // Paint above the pill without intercepting the gesture or moving the track.
    let layer = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("video_chapter_preview"),
    ));
    let mut job = egui::text::LayoutJob::simple(
        text,
        FontId::proportional(12.),
        Color32::WHITE,
        (pill.width() - 20.).clamp(40., 260.),
    );
    job.halign = egui::Align::Center;
    let galley = layer.layout_job(job);
    let size = galley.size() + egui::vec2(20., 10.);
    // The pointer chooses the time. The readout stays centered over Play.
    let rect =
        Align2::CENTER_BOTTOM.anchor_size(pill.center_top() - egui::vec2(0., INFO_INSET), size);
    layer.rect_filled(rect, 9., Color32::from_black_alpha(218));
    layer.galley(
        rect.center() - galley.rect.center().to_vec2(),
        galley,
        Color32::WHITE,
    );
}

/// The info pill's `(width, height)` in points — used both to lay it out and to duck the panels
/// above it. Measured from `ctx` fonts (no `Ui`), matching `info_line`'s hand layout exactly.
fn info_pill_size(ctx: &egui::Context, info: &InfoLine) -> (f32, f32) {
    let measure = |s: &str, size: f32| {
        ctx.fonts(|f| {
            f.layout_no_wrap(
                s.to_owned(),
                FontId::new(size, FontFamily::Proportional),
                Color32::PLACEHOLDER,
            )
            .size()
        })
    };
    let text = measure(&info.main, INFO_TEXT_SIZE);
    let has_icon = info.is_live || info.is_animated || info.is_audio;
    let has_codec = !info.codec.is_empty();
    let gap = 8.0;
    let mut w = INFO_PAD + text.x;
    if has_icon {
        w += gap + INFO_TEXT_SIZE + 1.0; // icon column
    }
    w += if has_codec {
        gap + measure(&info.codec, INFO_CODEC_SIZE).x + 12.0 + INFO_INSET
    } else {
        INFO_PAD
    };
    let mut h = text.y + 2.0 * INFO_INSET;
    // The playback row (task #79): floor the width so the bar is usable even under
    // a short filename; add the row's height. Same numbers as `info_line`'s layout.
    if let Some(pr) = &info.progress {
        // Reserve the same timeline for every clip, independent of the title,
        // chapter discovery, and the number of digits in the current time.
        w = (ctx.screen_rect().width() - 2. * EDGE).clamp(1., 620.);
        h += 2. * INFO_ROW_GAP + CONTROL_HEIGHT + measure(&pr.elapsed, INFO_TIME_SIZE).y;
    }
    (w, h)
}

/// Snap a rect's origin and size to the physical pixel grid at `ppp`, so egui's rounded
/// corners and thin borders land on whole pixels instead of smearing across fractional ones
/// — noticeably crisper corners on HiDPI, where a fractionally-positioned pill otherwise
/// feathers its arcs unevenly.
fn snap_rect(rect: egui::Rect, ppp: f32) -> egui::Rect {
    let snap = |v: f32| (v * ppp).round() / ppp;
    egui::Rect::from_min_size(
        egui::pos2(snap(rect.min.x), snap(rect.min.y)),
        egui::vec2(snap(rect.width()), snap(rect.height())),
    )
}

/// The one-line info readout: `folder/name · W×H`, an optional Live-Photo / animation mark, and
/// an optional codec badge (a nested round-rect concentric with the pill). Bottom-corner per the
/// alignment setting, laid out by hand so everything shares one vertical center. Non-interactive
/// on stills; with the playback row (a live video) the bar is a click/drag scrubber and the pill
/// joins the pointer-routing gate (`App::video_bar_interactive`).
fn info_line(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    photo: egui::Rect,
    info: &InfoLine,
    actions: &mut Vec<PanelAction>,
) {
    let alpha = info_alpha(alpha, info.progress.is_some(), p.dark);
    let (w, pill_h) = info_pill_size(ctx, info);
    // Position by an explicit `fixed_pos` from the *known* pill width — NOT `Area::anchor`,
    // which positions off the previous frame's size (immediate-mode). Since the overlay is
    // retained (re-renders once per photo) and the width changes per photo, a width-dependent
    // anchor (center / right) would be placed using the *previous* photo's width and never
    // correct — the info line bounced between photos. Matches `build`'s `info_span` x0 exactly.
    let x0 = pill_left(photo, info.align, w);
    let y0 = photo.bottom() - EDGE - pill_h;
    egui::Area::new(egui::Id::new("blaze_info_line"))
        .fixed_pos(egui::pos2(x0, y0))
        // Authoritative fixed position. `constrain: true` (egui's default) re-clamps the area to
        // the screen using the *previous* frame's stored size — so a right-aligned pill (right edge
        // at the screen edge) whose line shrank vs the last photo got shoved left and bounced.
        // Center never triggered the clamp (far from any edge), which is why only right/edge
        // alignment was affected. We size the content to `w` ourselves, so no clamp is needed.
        .constrain(false)
        // Interactive only while the playback bar is present (a live video): the
        // plain readout must never intercept clicks meant for the photo.
        .interactable(info.progress.is_some())
        .movable(false)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            // Mid-fade: scale everything painted below and keep frames coming
            // until the ramp lands (the shell owns the fade clock).
            if info.fade < 1.0 {
                ui.set_opacity(info.fade.clamp(0.0, 1.0));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(16));
            }
            let has_icon = info.is_live || info.is_animated || info.is_audio;
            let icon_sz = INFO_TEXT_SIZE + 1.0;
            let gap = 8.0;
            let (badge_bg, badge_fg) = badge_colors(p);
            let codec_g = (!info.codec.is_empty()).then(|| {
                galley(
                    ui,
                    &info.codec,
                    FontId::new(INFO_CODEC_SIZE, FontFamily::Proportional),
                    badge_fg,
                    f32::INFINITY,
                )
            });
            let badge_w = codec_g.as_ref().map_or(0.0, |g| g.size().x + 12.0);
            let after = if has_icon { icon_sz + gap } else { 0.0 }
                + if codec_g.is_some() {
                    badge_w + gap
                } else {
                    0.0
                };
            let text_g = middle_truncate(
                ui,
                &info.main,
                FontId::proportional(INFO_TEXT_SIZE),
                p.text,
                if info.progress.is_some() {
                    (w - 2. * INFO_PAD - after).max(1.)
                } else {
                    f32::INFINITY
                },
            );
            let text_w = text_g.size().x;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, pill_h), egui::Sense::hover());
            // Snap the pill to the physical pixel grid so its rounded corners + hairline
            // border land on whole pixels (crisper on HiDPI). All content below is placed
            // off this snapped rect.
            let ppp = ui.ctx().pixels_per_point();
            let rect = snap_rect(rect, ppp);

            // Pill: soft shadow, then the translucent surface + hairline border.
            ui.painter().add(
                egui::epaint::Shadow {
                    offset: egui::vec2(0.0, 3.0),
                    blur: 12.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(60),
                }
                .as_shape(rect, Rounding::same(INFO_RADIUS)),
            );
            let fill = panel_surface(p);
            // Crisp analytic corners (task #57 follow-up): draw the pill fill + hairline
            // border with an SDF shader instead of egui's tessellated rounded rect, which
            // feathers its arcs unevenly on HiDPI. The shadow above stays egui (its blur
            // hides any corner imperfection).
            crate::sdf_rect::round_rect(
                ui,
                rect,
                INFO_RADIUS,
                Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), alpha),
                1.0,
                separator(p),
            );

            // Content: a single row centers on the pill; with the playback row
            // (task #79), the summary owns the top band and the row sits below.
            let row1_h = text_g.size().y;
            let cy = if info.progress.is_some() {
                rect.top() + INFO_INSET + row1_h / 2.0
            } else {
                rect.center().y
            };
            let mut x = if info.progress.is_some() {
                rect.center().x - (text_w + after) / 2.
            } else {
                rect.left() + INFO_PAD
            };
            let line = paint_vtext(ui, x, cy, &text_g);
            x += text_w + gap;
            if has_icon {
                let icon = if info.is_audio {
                    Icon::Waveform
                } else if info.is_live {
                    Icon::LivePhoto
                } else {
                    Icon::Film
                };
                let tint = blaze_ui::icon::tone_color(Tone::Neutral, p);
                blaze_ui::icon::paint_on_line(ui, x + icon_sz / 2.0, line, icon_sz, icon, tint);
                x += icon_sz + gap;
            }
            if let Some(cg) = codec_g {
                // The badge belongs to the summary ROW, not the pill: with the
                // playback row present, `pill_h` spans both rows and a pill-height
                // badge bleeds down over the bar (owner-reported). `row1_h` equals
                // the old `pill_h - 2·INSET` in the single-row case exactly.
                let badge_h = row1_h;
                let badge = snap_rect(
                    egui::Rect::from_min_size(
                        egui::pos2(x, cy - badge_h / 2.0),
                        egui::vec2(badge_w, badge_h),
                    ),
                    ppp,
                );
                crate::sdf_rect::round_rect(
                    ui,
                    badge,
                    INFO_RADIUS - INFO_INSET,
                    badge_bg,
                    0.0,
                    Color32::TRANSPARENT,
                );
                // The badge centers its text in a box both ways — center on the galley's ink
                // bounds, which is exact for any case.
                paint_text_centered(ui, badge.center(), &cg);
            }

            // The playback row (task #79): elapsed left, total right, the bar
            // filling the span between — brand-accent fill over a dim track.
            if let Some(pr) = &info.progress {
                // While the video plays, glide: ask egui for a ~30 Hz timed
                // repaint (the overlay honors `repaint_at`), so the knob moves
                // smoothly instead of jumping on the once-a-second text refresh.
                // Paused/ended requests nothing — the texture stays retained.
                // A song's knob crawls: the shell draws again when it has moved half a pixel.
                if pr.playing && !pr.song {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(33));
                }
                let time_font = FontId::new(INFO_TIME_SIZE, FontFamily::Proportional);
                let el_g = galley(
                    ui,
                    &pr.elapsed,
                    time_font.clone(),
                    p.text_secondary,
                    f32::INFINITY,
                );
                let controls_top = rect.top() + INFO_INSET + row1_h + INFO_ROW_GAP;
                let active = playback::controls(ui, p, rect, controls_top, pr, actions);
                let row_top = controls_top + CONTROL_HEIGHT + INFO_ROW_GAP;
                let rcy = row_top + el_g.size().y / 2.0;
                let x = rect.left() + INFO_PAD;
                let slot = pr
                    .total
                    .as_deref()
                    .map(|t| {
                        galley(ui, t, time_font.clone(), p.text_secondary, f32::INFINITY)
                            .size()
                            .x
                    })
                    .unwrap_or(0.)
                    .max(el_g.size().x);
                paint_vtext(ui, x + slot - el_g.size().x, rcy, &el_g);
                let bar_x0 = x + slot + INFO_BAR_GAP + INFO_BAR_KNOB_R;
                let mut bar_x1 = rect.right() - INFO_PAD;
                if let Some(total) = &pr.total {
                    let tot_g = galley(ui, total, time_font, p.text_secondary, f32::INFINITY);
                    let tx = rect.right() - INFO_PAD - tot_g.size().x;
                    paint_vtext(ui, tx, rcy, &tot_g);
                    bar_x1 = tx - INFO_BAR_GAP - INFO_BAR_KNOB_R;
                }
                if bar_x1 - bar_x0 > 8.0 {
                    let bar = snap_rect(
                        egui::Rect::from_min_max(
                            egui::pos2(bar_x0, rcy - INFO_BAR_H / 2.0),
                            egui::pos2(bar_x1, rcy + INFO_BAR_H / 2.0),
                        ),
                        ppp,
                    );
                    // The bar is a scrubber (task #79 follow-up): click/drag seeks
                    // to that fraction. The hit band is taller than the 4 px track
                    // so the knob is grabbable without pixel-hunting.
                    let hit = bar.expand2(egui::vec2(INFO_BAR_KNOB_R, INFO_BAR_HIT_PAD));
                    let resp = ui.interact(
                        hit,
                        egui::Id::new("blaze_video_bar"),
                        egui::Sense::click_and_drag(),
                    );
                    // For a screen reader: where it is, in words (task #427).
                    let at = match &pr.total {
                        Some(total) => format!("{} of {total}", pr.elapsed),
                        None => pr.elapsed.clone(),
                    };
                    ui.ctx().accesskit_node_builder(resp.id, |b| {
                        b.set_role(egui::accesskit::Role::Slider);
                        b.set_name("Time");
                        b.set_value(at);
                    });
                    let engaged = resp.is_pointer_button_down_on() || resp.dragged();
                    if let Some(previous) = pr.held {
                        let held = ui.input(|i| i.focused)
                            && (active || engaged || ui.rect_contains_pointer(rect));
                        if held != previous {
                            actions.push(PanelAction::VideoControlsHeld(held));
                        }
                    }
                    // One cursor for hover AND drag: the seek-bar convention (the
                    // moving knob is the drag feedback). Grab/Grabbing has no native
                    // Windows cursor — winit falls back to a distracting crosshair.
                    if resp.hovered() || engaged {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    // While engaged, show (and seek to) the pointer's fraction —
                    // immediate feedback; the core's row catches up on landing.
                    let mut frac = pr.fraction.clamp(0.0, 1.0);
                    if let Some(pos) = resp.interact_pointer_pos() {
                        if engaged || resp.clicked() || resp.drag_stopped() {
                            frac = ((pos.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
                            // Re-seek only on real movement (≥ 1 px), so holding
                            // still doesn't flood the producer with reseeks.
                            let sent = egui::Id::new("blaze_video_bar_sent");
                            let last: Option<(f32, f64)> = ui.data(|d| d.get_temp(sent));
                            let now = ui.input(|i| i.time);
                            let dragging = resp.dragged() && !resp.drag_stopped();
                            // The press itself is a precise seek, but the gesture has
                            // begun: audio must not resume before the first drag step.
                            let held = engaged && !resp.drag_stopped() && !resp.clicked();
                            // As on Mac, let the decoder work for 60 ms between
                            // drag targets. Never throttle a click or release.
                            if resp.clicked()
                                || resp.drag_stopped()
                                || last.is_none_or(|(f, t)| {
                                    (f - frac).abs() * bar.width() >= 1.0
                                        && (!dragging || now - t >= 0.06)
                                })
                            {
                                ui.data_mut(|d| d.insert_temp(sent, (frac, now)));
                                actions.push(PanelAction::SeekVideo {
                                    fraction: frac,
                                    dragging,
                                    held,
                                });
                            }
                        }
                    }
                    let round = Rounding::same(bar.height() / 2.0);
                    ui.painter()
                        .rect_filled(bar, round, p.text_secondary.gamma_multiply(0.35));
                    if frac > 0.0 {
                        let fill_w = (bar.width() * frac).max(bar.height());
                        let fill =
                            egui::Rect::from_min_size(bar.min, egui::vec2(fill_w, bar.height()));
                        ui.painter().rect_filled(fill, round, p.accent);
                    }
                    if let Some(c) = &pr.chapters {
                        let hover = if (resp.hovered() || engaged) && pr.picker.is_none() {
                            ui.input(|i| i.pointer.latest_pos())
                        } else {
                            None
                        };
                        paint_chapters(ui, p, rect, bar, c, hover);
                    }
                    // The position knob: a round grab handle riding the fill's
                    // leading edge, slightly enlarged under the pointer.
                    let knob_x = bar.left() + bar.width() * frac;
                    let knob_r = if resp.hovered() || engaged {
                        INFO_BAR_KNOB_R + 1.0
                    } else {
                        INFO_BAR_KNOB_R
                    };
                    ui.painter().circle_filled(
                        egui::pos2(knob_x, bar.center().y),
                        knob_r,
                        if resp.hovered() || engaged {
                            lighten(p.accent, 0.18)
                        } else {
                            p.accent
                        },
                    );
                }
            }
        });
}

// ── Scan pill (folder-scan progress) ─────────────────────────────────────────

/// The pill corner radius (SwiftUI `panelBackground(cornerRadius: 14)`).
const SCAN_RADIUS: f32 = 14.0;
/// The pill's inner padding (SwiftUI `.padding(.horizontal, 16).padding(.vertical, 10)`).
const SCAN_PAD_H: f32 = 16.0;
const SCAN_PAD_V: f32 = 10.0;
/// Fixed width of the middle text column so the spinner + Cancel don't shift as the count /
/// sub-folder tick (SwiftUI `textWidth: 300`).
const SCAN_TEXT_W: f32 = 300.0;
/// Spinner square (SwiftUI `frame(width: 16, height: 16)`).
const SCAN_SPINNER: f32 = 16.0;
/// Gap between the pill's columns (SwiftUI `HStack(spacing: 12)`).
const SCAN_GAP: f32 = 12.0;
/// Gap between the two text rows (SwiftUI `VStack(spacing: 2)`).
const SCAN_LINE_GAP: f32 = 2.0;
/// Type sizes: heading + count at `.callout` (~13.5), the sub-folder at `.caption` (~11.5).
const SCAN_HEADING_SIZE: f32 = 13.5;
const SCAN_COUNT_SIZE: f32 = 13.0;
const SCAN_SUB_SIZE: f32 = 11.5;
const SCAN_CANCEL_SIZE: f32 = 13.0;

/// The ambient scan pill: a spinner, `Scanning <Name>` with the running count, the current
/// sub-folder, and a **Cancel** button — hand-laid so the spinner, text, divider, and button
/// share one vertical center (egui won't center a two-line column against a widget for us).
fn scan_pill(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    photo: egui::Rect,
    pill: &ScanPill,
    actions: &mut Vec<PanelAction>,
) {
    let verb = if pill.opening { "Opening" } else { "Scanning" };
    let heading = format!("{verb} {}", pill.name);
    // Group the count with thousands separators (like the Inspector's "1,234 bytes") — a deep
    // recursive scan reaches six or seven digits, and "1232945 found" is hard to parse.
    //
    // Before the first match, say "Searching…" rather than "0 found", so a deep-but-sparse
    // tree doesn't look like it has failed. Ported from the Scanning dialog this pill replaced
    // (task #126): the pill now covers the PRE-bootstrap phase too, where the count is zero by
    // definition, so without this it would read "0 found" for that entire phase — which is the
    // exact impression the dialog's fallback was written to avoid.
    let count = if pill.opening {
        String::new()
    } else if pill.found == 0 {
        "Searching\u{2026}".to_string()
    } else {
        format!(
            "{} found",
            blaze_hud::hud::format_thousands(pill.found as u64)
        )
    };

    let head_font = FontId::new(
        SCAN_HEADING_SIZE,
        FontFamily::Name(blaze_ui::SEMIBOLD.into()),
    );
    let count_font = FontId::new(SCAN_COUNT_SIZE, FontFamily::Proportional);
    let sub_font = FontId::new(SCAN_SUB_SIZE, FontFamily::Proportional);
    let cancel_font = FontId::new(SCAN_CANCEL_SIZE, FontFamily::Proportional);

    // Measure row heights + the Cancel width off `ctx` (no `Ui`) so the pill can be sized
    // before the window body. Always reserve both text rows (blank sub-folder → a held
    // height) so the pill doesn't jump when the folder line appears/disappears.
    let measure_h = |size: f32| {
        ctx.fonts(|f| {
            f.layout_no_wrap(
                "Ag".to_owned(),
                FontId::new(size, FontFamily::Proportional),
                Color32::PLACEHOLDER,
            )
            .size()
            .y
        })
    };
    let line1_h = measure_h(SCAN_HEADING_SIZE);
    let line2_h = measure_h(SCAN_SUB_SIZE);
    let col_h = line1_h + SCAN_LINE_GAP + line2_h;
    let content_h = col_h.max(SCAN_SPINNER);
    let cancel_w = ctx.fonts(|f| {
        f.layout_no_wrap(
            "Cancel".to_owned(),
            cancel_font.clone(),
            Color32::PLACEHOLDER,
        )
        .size()
        .x
    });
    let content_w = SCAN_SPINNER + SCAN_GAP + SCAN_TEXT_W + SCAN_GAP + 1.0 + SCAN_GAP + cancel_w;

    sdf_panel(
        ctx,
        p,
        alpha,
        "blaze_scan_pill",
        Align2::CENTER_TOP,
        // In the middle of the picture's part of the window: Browse lies over the rest, and the native one hid half of
        // the pill (JD).
        in_photo(ctx, photo, Align2::CENTER_TOP, egui::vec2(0.0, EDGE)),
        f32::INFINITY,
        SCAN_RADIUS,
        egui::Margin::symmetric(SCAN_PAD_H, SCAN_PAD_V),
        1.0,
        |ui| {
            ui.set_width(content_w);
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(content_w, content_h), egui::Sense::hover());
            let cy = rect.center().y;
            let mut x = rect.left();

            // Spinner — hand-drawn (like the panel's other geometric glyphs) and advanced by
            // frame time at a throttled ~30 fps, so it spins without `egui::Spinner`'s
            // per-frame repaint churning the overlay for a whole large scan.
            draw_spinner(
                ui,
                egui::pos2(x + SCAN_SPINNER / 2.0, cy),
                SCAN_SPINNER / 2.0,
                30,
                p,
            );
            x += SCAN_SPINNER + SCAN_GAP;

            // Text column: line 1 = heading (left, truncated) + count (right); line 2 = the
            // sub-folder being walked, both centered as a block on the pill's centerline.
            let col_l = x;
            let col_r = x + SCAN_TEXT_W;
            let col_top = cy - col_h / 2.0;
            let line1_cy = col_top + line1_h / 2.0;
            let line2_cy = col_top + line1_h + SCAN_LINE_GAP + line2_h / 2.0;
            let count_g = galley(ui, &count, count_font, panel_secondary(p), f32::INFINITY);
            let count_w = count_g.size().x;
            let head_max = (SCAN_TEXT_W - count_w - 8.0).max(24.0);
            let head_g = galley(ui, &heading, head_font, p.text, head_max);
            paint_vtext(ui, col_l, line1_cy, &head_g);
            paint_vtext(ui, col_r - count_w, line1_cy, &count_g);
            if !pill.current.is_empty() {
                let sub_g = galley(ui, &pill.current, sub_font, panel_secondary(p), SCAN_TEXT_W);
                paint_vtext(ui, col_l, line2_cy, &sub_g);
            }
            x = col_r + SCAN_GAP;

            // Divider rule — spans the full pill height, edge to edge. It reaches into the
            // pill's vertical padding, which `ui.painter()` would crop (that painter is clipped
            // to the content rect, inside the inner margin), so paint it on the unclipped layer
            // painter from the true pill top to bottom (content rect grown by the padding).
            let div = egui::Rect::from_min_max(
                egui::pos2(x, rect.top() - SCAN_PAD_V),
                egui::pos2(x + 1.0, rect.bottom() + SCAN_PAD_V),
            );
            ui.ctx()
                .layer_painter(ui.layer_id())
                .rect_filled(div, Rounding::ZERO, separator(p));
            x += 1.0 + SCAN_GAP;

            // Cancel button — accent text, a full-height hit target, pointer cursor on hover.
            let btn = egui::Rect::from_min_size(
                egui::pos2(x, rect.top()),
                egui::vec2(cancel_w, content_h),
            );
            let resp = ui.interact(btn, ui.id().with("scan_cancel"), egui::Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let color = if resp.hovered() {
                lighten(p.accent, 0.18)
            } else {
                p.accent
            };
            let cancel_g = galley(ui, "Cancel", cancel_font, color, f32::INFINITY);
            paint_vtext(ui, x, cy, &cancel_g);
            if resp.clicked() {
                actions.push(PanelAction::CancelScan);
            }
        },
    );
}

/// Blend `c` toward white by `t` (a subtle hover lift for the Cancel button).
fn lighten(c: Color32, t: f32) -> Color32 {
    let mix = |v: u8| (v as f32 + (255.0 - v as f32) * t).round() as u8;
    Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
}

/// Scale a straight (unmultiplied) color's alpha by `f` (clamped 0..=1) — used to fade
/// SDF-shader fills/borders, which `egui::Ui::set_opacity` can't touch (see `draw_open_button`).
fn mul_alpha(c: Color32, f: f32) -> Color32 {
    let a = (c.a() as f32 * f.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// A rotating arc spinner centered on `center`, radius `r`, advanced by egui's frame time —
/// a fading tail (full alpha at the head → transparent at the tail). It's drawn `rate` times a
/// second, so a long scan doesn't re-render the overlay every frame.
fn draw_spinner(ui: &egui::Ui, center: egui::Pos2, r: f32, rate: u32, p: &Palette) {
    use std::f32::consts::TAU;
    let base = panel_secondary(p);
    let t = ui.input(|i| i.time) as f32;
    let head = (t * 3.2) % TAU; // angular speed
    let sweep = TAU * 0.72; // ~260° visible arc
    let segs = 20;
    let painter = ui.painter();
    for k in 0..segs {
        let f = k as f32 / segs as f32;
        let a0 = head - sweep * f;
        let a1 = head - sweep * (k + 1) as f32 / segs as f32;
        // Fade the tail so the leading end reads brightest (the spin direction).
        let alpha = ((1.0 - f) * base.a() as f32).round() as u8;
        let c = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha);
        painter.line_segment(
            [
                egui::pos2(center.x + r * a0.cos(), center.y + r * a0.sin()),
                egui::pos2(center.x + r * a1.cos(), center.y + r * a1.sin()),
            ],
            Stroke::new((r / 4.0).max(1.5), c),
        );
    }
    // egui takes a frame off, to be on time: asked for 33 ms, it came back after 16.
    let ahead = ui.input(|i| i.predicted_dt);
    ui.ctx()
        .request_repaint_after_secs(1.0 / rate as f32 + ahead);
}

// ── Welcome / empty-state ─────────────────────────────────────────────────────

/// The open button's inner padding — the **right** inset (keycap → button edge) and the
/// keycap's top/bottom margin, so the keycap nests in the button's right end with equal margin
/// on three sides. The left inset is [`OPEN_PAD_LEFT`] (a touch more, so the icon isn't jammed
/// against the rounded corner).
const OPEN_PAD: f32 = 8.0;
/// The left inset (button edge → icon) — a few px more than [`OPEN_PAD`] so the icon has room
/// off the (larger, concentric) left corner.
const OPEN_PAD_LEFT: f32 = OPEN_PAD + 4.0;
/// The open button's leading icon size + the gap after it (SwiftUI `.padding(.leading, 8)`).
const OPEN_ICON: f32 = 16.0;
const OPEN_ICON_GAP: f32 = 8.0;
/// The minimum gap between the label and the trailing keycap (SwiftUI `Spacer(minLength: 14)`).
const OPEN_SPACER_MIN: f32 = 14.0;
/// Button height = the keycap height + `OPEN_PAD` above and below it, so the keycap sits with
/// equal margin on three sides (the nesting math).
const OPEN_BTN_H: f32 = HELP_KEYCAP_H + 2.0 * OPEN_PAD;
/// Button radius = the keycap radius + `OPEN_PAD`, so the button's right corners run
/// **concentric** with the keycap's — the keycap nests perfectly.
const OPEN_BTN_RADIUS: f32 = KEYCAP_RADIUS + OPEN_PAD;
/// The open button label type size.
const OPEN_LABEL_SIZE: f32 = 14.0;
/// The uniform vertical gap in the welcome stack — between the two buttons **and** between the
/// buttons and the hint, so the spacing reads consistent.
const OPEN_STACK_GAP: f32 = 18.0;
const OPEN_HINT_SIZE: f32 = 13.0;

/// What the welcome screen's button for Browse does next.
fn welcome_browse_label(open: bool) -> &'static str {
    match open {
        true => "Hide Browser",
        false => "Browse Files",
    }
}

/// The welcome / empty-state surface: two equal-width Open File / Open Folder buttons stacked
/// over a "or drag and drop here" hint, centered on screen, with [`navigation_tips`] at the
/// bottom — the egui skin of the SwiftUI `EmptyStateView`. Transparent (no card): it sits
/// directly on the empty canvas.
/// `left`: Browse's width, so that it's centred on the picture's part of the window.
fn welcome_panel(
    ctx: &egui::Context,
    p: &Palette,
    welcome: &WelcomePanel,
    photo: egui::Rect,
    actions: &mut Vec<PanelAction>,
) {
    let opens = egui::Area::new(egui::Id::new("blaze_welcome"))
        .anchor(
            Align2::CENTER_CENTER,
            in_photo(ctx, photo, Align2::CENTER_CENTER, egui::Vec2::ZERO),
        )
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            // Both buttons take the wider one's natural content width, so they line up
            // (SwiftUI's `OpenButtonWidth` preference key).
            let browse = welcome.browse_key.as_deref();
            let browse_label = welcome_browse_label(welcome.browse_open);
            let folder = !welcome.browse || WELCOME_OPEN_FOLDER_TOO;
            let mut w = open_button_width(ui, "Open File", &welcome.file_key);
            if folder {
                w = w.max(open_button_width(ui, "Open Folder", &welcome.folder_key));
            }
            if let Some(key) = browse {
                // Room for either word, so that nothing moves with a click.
                for open in [false, true] {
                    w = w.max(open_button_width(ui, welcome_browse_label(open), key));
                }
            }
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            if open_button(ui, p, Icon::File, "Open File", &welcome.file_key, w) {
                actions.push(PanelAction::OpenFile);
            }
            ui.add_space(OPEN_STACK_GAP);
            // Browse in Open Folder's place, with the toolbar's icon for it; Open Folder stays in the File menu. Each
            // button has the same gap after it, the last one before the hint.
            if let Some(key) = browse {
                if open_button(ui, p, Icon::Browse, browse_label, key, w) {
                    actions.push(PanelAction::ToggleBrowse);
                }
                ui.add_space(OPEN_STACK_GAP);
            }
            if folder {
                if open_button(ui, p, Icon::Folder, "Open Folder", &welcome.folder_key, w) {
                    actions.push(PanelAction::OpenFolder);
                }
                ui.add_space(OPEN_STACK_GAP);
            }
            // Centered under the button column. It takes the column's width and may be wider than
            // it, so the buttons stay put. Only where a drop arrives.
            if welcome.drops {
                let hint = tip_text(ui, p, "or drag and drop here");
                let (hrect, _) =
                    ui.allocate_exact_size(egui::vec2(w, hint.size().y), egui::Sense::hover());
                paint_vtext(
                    ui,
                    hrect.center().x - hint.size().x / 2.0,
                    hrect.center().y,
                    &hint,
                );
            }
        });
    if !welcome.message_up {
        navigation_tips(ctx, p, welcome, opens.response.rect.bottom(), photo);
    }
}

/// A quiet line of the welcome screen.
fn tip_text(ui: &egui::Ui, p: &Palette, text: &str) -> std::sync::Arc<egui::Galley> {
    let font = FontId::new(OPEN_HINT_SIZE, FontFamily::Proportional);
    galley(ui, text, font, panel_secondary(p), f32::INFINITY)
}

/// The keys that move through files, under a heading at the bottom of the welcome screen: each a
/// keycap like the Open buttons' and what it does, with nothing to click. A command without a key
/// is left out, and so is all of it in a window too short to keep it clear of `above`.
fn navigation_tips(
    ctx: &egui::Context,
    p: &Palette,
    welcome: &WelcomePanel,
    above: f32,
    photo: egui::Rect,
) {
    /// Heading to keys, a keycap to its word, and one tip to the next.
    const HEADING_GAP: f32 = 12.0;
    const KEY_GAP: f32 = 7.0;
    const TIP_GAP: f32 = 26.0;
    let tips: Vec<_> = [(&welcome.next_key, "Next"), (&welcome.prev_key, "Previous")]
        .into_iter()
        .filter(|(key, _)| !key.trim().is_empty())
        .collect();
    let height = OPEN_HINT_SIZE * 1.3 + HEADING_GAP + HELP_KEYCAP_H;
    if tips.is_empty() || photo.bottom() - EDGE - height < above + OPEN_STACK_GAP {
        return;
    }
    egui::Area::new(egui::Id::new("blaze_navigation_tips"))
        .anchor(
            Align2::CENTER_BOTTOM,
            in_photo(ctx, photo, Align2::CENTER_BOTTOM, egui::vec2(0.0, -EDGE)),
        )
        .order(egui::Order::Middle)
        .interactable(false)
        .show(ctx, |ui| {
            let tips: Vec<_> = tips
                .into_iter()
                .map(|(key, word)| (key, keycaps_width(ui, key), tip_text(ui, p, word)))
                .collect();
            let total = tips
                .iter()
                .map(|(_, w, word)| w + KEY_GAP + word.size().x)
                .sum::<f32>()
                + TIP_GAP * (tips.len() - 1) as f32;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(total, height), egui::Sense::hover());
            let heading = galley(
                ui,
                "Navigation",
                FontId::new(OPEN_HINT_SIZE, FontFamily::Name(blaze_ui::SEMIBOLD.into())),
                panel_secondary(p),
                f32::INFINITY,
            );
            paint_vtext(
                ui,
                rect.center().x - heading.size().x / 2.0,
                rect.top() + OPEN_HINT_SIZE * 0.65,
                &heading,
            );
            let (mut x, cy) = (rect.left(), rect.bottom() - HELP_KEYCAP_H / 2.0);
            for (key, w, word) in tips {
                draw_keycaps(ui, p, key, p.control, x + w, cy, 1.0);
                paint_vtext(ui, x + w + KEY_GAP, cy, &word);
                x += w + KEY_GAP + word.size().x + TIP_GAP;
            }
        });
}

/// The natural content width of an open button (`[icon] label ···· [keycap]`) — the welcome
/// buttons size to the wider one, and the play hint sizes to its own.
fn open_button_width(ui: &egui::Ui, label: &str, shortcut: &str) -> f32 {
    let lw = galley(
        ui,
        label,
        FontId::new(OPEN_LABEL_SIZE, FontFamily::Proportional),
        Color32::PLACEHOLDER,
        f32::INFINITY,
    )
    .size()
    .x;
    OPEN_PAD_LEFT
        + OPEN_ICON
        + OPEN_ICON_GAP
        + lw
        + OPEN_SPACER_MIN
        + keycaps_width(ui, shortcut)
        + OPEN_PAD
}

/// Paint an open button (`[icon] label ···· [keycap]`) into `rect` with the given `fill` — the
/// shared body of the welcome buttons and the play hint. The nesting math (height, radius) is
/// baked into `rect` / [`OPEN_BTN_RADIUS`] by the caller.
#[allow(clippy::too_many_arguments)]
fn draw_open_button(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    p: &Palette,
    icon: Icon,
    label: &str,
    shortcut: &str,
    fill: Color32,
    fade: f32,
) {
    // The pill's fill + hairline border are drawn by an SDF shader (an egui paint *callback*),
    // which `ui.set_opacity` — how the play hint fades its text/icons — cannot reach. So bake the
    // fade factor into their alpha here; the text/icons below are ordinary egui shapes and fade
    // via `set_opacity`. `fade` is 1.0 for the always-solid welcome buttons.
    let fill = mul_alpha(fill, fade);
    let border = mul_alpha(separator(p), fade);
    crate::sdf_rect::round_rect(ui, rect, OPEN_BTN_RADIUS, fill, 1.0, border);
    let cy = rect.center().y;
    let ix = rect.left() + OPEN_PAD_LEFT;
    let g = galley(
        ui,
        label,
        FontId::new(OPEN_LABEL_SIZE, FontFamily::Proportional),
        p.text,
        f32::INFINITY,
    );
    blaze_ui::icon::paint_with_label(ui, ix, cy, icon, OPEN_ICON, p.text, OPEN_ICON_GAP, &g);
    let on = Color32::TRANSPARENT;
    draw_keycaps(ui, p, shortcut, on, rect.right() - OPEN_PAD, cy, fade);
}

/// One welcome open button at fixed `width`, brightening on hover. Returns whether it was
/// clicked.
fn open_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    label: &str,
    shortcut: &str,
    width: f32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, OPEN_BTN_H), egui::Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let fill = if resp.hovered() {
        p.control_hover
    } else {
        p.control
    };
    draw_open_button(ui, rect, p, icon, label, shortcut, fill, 1.0);
    resp.clicked()
}

/// The **door card** (task #105): an archive's whole on-screen presence — the folder
/// artwork, its name, and the `Open` button — centred in the content area.
///
/// A door's decoded frame is a 1×1 transparent sentinel, so without this the viewer sees an
/// empty letterbox. It is *content chrome*: ambient and non-modal, but unlike the play hint
/// it never fades and it survives blazing — suppressing it would show a blank screen, which
/// reads as broken rather than fast.
///
/// **Built on the panel primitives, not hand-rolled** (owner, 2026-07-17: *"a bordered card
/// with a header section using a separator just like the Keyboard Shortcuts panel"*). Same
/// [`sdf_panel`] frame, same [`panel_header`] type via [`TITLE_SIZE`], same [`groove`]
/// separator — so it is a sibling of Help and the Inspector rather than a lookalike that
/// drifts. It takes no ✕: a door isn't dismissible, you navigate off it.
///
/// **Sizing (plan 105 §5).** The artwork is capped at `DOOR_ART_PT` *and* at its native
/// resolution for this display (`asset_px / pixels_per_point`), so it is never magnified,
/// then shrinks to whatever the window allows. On a cramped window (the macOS minimum is
/// 520×360) the **art gives way first** and the name and button keep their readable sizes.
/// The asset arrives cropped to its content (`engine::door_artwork`), so the insets here
/// mean what they say.
fn door_card(
    ctx: &egui::Context,
    p: &Palette,
    base_alpha: u8,
    content: egui::Rect,
    card: &blaze_app_core::app_core::DoorCard,
    actions: &mut Vec<PanelAction>,
) {
    if card.contents != Contents::Unknown {
        return door_card_with_contents(ctx, p, base_alpha, content, card, actions);
    }
    /// The design cap for the artwork's **width**, in points.
    ///
    /// It sizes the *frame*; what the eye measures is the folder inside it, which is 91% of
    /// that (`engine::door_artwork` crops to the shadow, and the shadow is what's left). Own
    /// the two together: 162 pt of frame ≈ 148 pt of folder — 25% more than this drew before
    /// the crop was fixed, which is the size the owner asked for (2026-07-17). Keep it in
    /// step with the SwiftUI card's `artCap`.
    const DOOR_ART_PT: f32 = 162.0;
    /// The card **adapts** to its filename between these bounds. Most archive names are
    /// short, and a card sized for the worst case is a slab of empty space; but an
    /// unbounded one becomes a banner that collides with the tree and Inspector on a narrow
    /// window (owner, 2026-07-17). Past `DOOR_W_MAX` — or past whatever the window allows —
    /// the name middle-elides instead of widening it further.
    const DOOR_W_MIN: f32 = 216.0;
    const DOOR_W_MAX: f32 = 340.0;
    /// Inset around the body (art / name / button) — the **same** on every side, so the
    /// card's padding reads as one value rather than four guesses.
    const BODY_PAD: f32 = 16.0;
    /// Between the body's rows — one value, so the art→name and name→button gaps match.
    const GAP: f32 = 12.0;

    let art = door_art_texture(ctx);
    let name_font = FontId::new(15.0, FontFamily::Proportional);
    let title_font = FontId::new(TITLE_SIZE, FontFamily::Name(blaze_ui::SEMIBOLD.into()));

    // Width follows the name, clamped: never narrower than the art + button need, never
    // wider than a card should be, and never wider than the room it sits in.
    let text_w = |s: &str, f: &FontId| -> f32 {
        ctx.fonts(|fonts| {
            fonts
                .layout_no_wrap(s.to_string(), f.clone(), p.text)
                .size()
                .x
        })
    };

    // Never magnify: cap at the design size *and* at the asset's native size for this
    // display's scale, then fit the window (art first). `EDGE` keeps the card off the
    // viewport's edges.
    let room = content.shrink(EDGE);
    let door_w = (text_w(&card.name, &name_font) + 2.0 * BODY_PAD)
        .max(text_w(&card.format, &title_font) + 2.0 * HEADER_PAD_H)
        .clamp(DOOR_W_MIN, DOOR_W_MAX)
        .min(room.width().max(DOOR_W_MIN));
    let aspect = art.map_or(1.0, |(_, w, h)| w as f32 / h.max(1) as f32);
    let native_pt = art
        .map(|(_, w, _)| w as f32 / ctx.pixels_per_point())
        .unwrap_or(DOOR_ART_PT);
    let name_h = ctx.fonts(|f| f.row_height(&name_font));
    // Everything but the artwork and its gap. `card_h` below adds those back, so the fit
    // and the placement can never disagree about the card's height.
    let chrome_h = HEADER_H + 1.0 /* the groove */ + 2.0 * BODY_PAD + name_h + GAP + OPEN_BTN_H;
    let art_pt = DOOR_ART_PT
        .min(native_pt)
        .min(door_w - 2.0 * BODY_PAD)
        .min((room.height() - chrome_h - GAP).max(0.0) * aspect)
        .max(0.0);
    let art_size = egui::vec2(art_pt, art_pt / aspect);
    let show_art = art_pt > 32.0;

    // Place it from a size we **computed**, not one egui measured last time.
    //
    // `sdf_panel`'s Window is auto-sized, and an anchored auto-sized Window is positioned
    // from the rect egui cached on its previous run (this file says so a few lines down:
    // "egui's auto-sized Window caches its rect and updates it a frame late"). Every other
    // panel is immune because its width is a constant — this card's width follows the
    // filename, so a `CENTER_CENTER` anchor centred each door using the *previous* door's
    // width. And because the retained overlay only rebuilds when the shell dirties it,
    // egui's settle frame never came: the error persisted for the whole door, cleared on
    // the next one, and re-appeared on the one after that (owner, 2026-07-17).
    //
    // Anchoring the **top-left** to a position we derive from `door_w`/`card_h` removes the
    // dependency entirely: no cached size, nothing to settle, correct on the first frame.
    let card_h = chrome_h + if show_art { art_size.y + GAP } else { 0.0 };
    let top_left = content.center() - egui::vec2(door_w, card_h) / 2.0;
    let offset = top_left - ctx.screen_rect().left_top();
    card_panel(
        ctx,
        p,
        base_alpha,
        "blaze_door_card",
        Align2::LEFT_TOP,
        offset,
        room.height().max(120.0),
        PANEL_RADIUS,
        egui::Margin::ZERO,
        1.0,
        |ui| {
            ui.set_width(door_w);
            ui.set_max_width(door_w);
            ui.spacing_mut().item_spacing.y = 0.0;

            // The header: the panel type, centred (the card has no ✕ to balance against),
            // then the same groove every panel puts under its header.
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), HEADER_H),
                egui::Sense::hover(),
            );
            let g = galley(
                ui,
                &card.format,
                FontId::new(TITLE_SIZE, FontFamily::Name(blaze_ui::SEMIBOLD.into())),
                p.text,
                f32::INFINITY,
            );
            paint_vtext(ui, rect.center().x - g.size().x / 2.0, rect.center().y, &g);
            groove(ui, p);

            egui::Frame::none()
                .inner_margin(egui::Margin::same(BODY_PAD))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        // The art is the first thing to go on a cramped window.
                        if show_art {
                            if let Some((tex, _, _)) = art {
                                ui.add(
                                    egui::Image::new((tex, art_size)).fit_to_exact_size(art_size),
                                );
                                ui.add_space(GAP);
                            }
                        }
                        // Middle-elided so a long name keeps its extension — the same rule
                        // the thumb strip's cells use.
                        let avail = (door_w - 2.0 * BODY_PAD).max(80.0);
                        let name =
                            middle_truncate(ui, &card.name, name_font.clone(), p.text, avail);
                        ui.label(name);
                        ui.add_space(GAP);

                        let w = open_button_width(ui, "Open", &card.shortcut);
                        let (rect, resp) =
                            ui.allocate_exact_size(egui::vec2(w, OPEN_BTN_H), egui::Sense::click());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        let btn = if resp.hovered() {
                            p.control_hover
                        } else {
                            p.control
                        };
                        draw_open_button(
                            ui,
                            rect,
                            p,
                            Icon::Archive,
                            "Open",
                            &card.shortcut,
                            Color32::from_rgba_unmultiplied(btn.r(), btn.g(), btn.b(), 255),
                            1.0,
                        );
                        if resp.clicked() {
                            actions.push(PanelAction::PlayPause);
                        }
                    });
                });
        },
    );
}

/// The same card for an archive that can say what's in it (task #419): a small picture beside its name, then the names at the top of it. The Mac's is `DoorCardView`, with the same
/// measurements. In a low window the names go first.
fn door_card_with_contents(
    ctx: &egui::Context,
    p: &Palette,
    base_alpha: u8,
    content: egui::Rect,
    card: &blaze_app_core::app_core::DoorCard,
    actions: &mut Vec<PanelAction>,
) {
    use diz::{AROUND, HEAD, LINE};
    const PAD: f32 = 14.0;
    const ART: f32 = 58.0;
    let name_font = FontId::new(15.0, FontFamily::Proportional);
    let row_font = FontId::new(13.0, FontFamily::Proportional);
    let small_font = FontId::new(12.0, FontFamily::Proportional);
    let room = content.shrink(EDGE);
    let opens = card.contents.can_be_opened();
    let rooms = diz::rooms(room.size(), &card.contents, ctx.pixels_per_point());
    let diz::Rooms {
        lines,
        list,
        button,
        width,
        height,
        ..
    } = rooms;
    let (rows, more) = match &card.contents {
        Contents::Known(inside) if lines > 0 => inside.fit(lines),
        _ => (&[][..], String::new()),
    };
    let note = card.contents.note().filter(|_| lines > 1);
    // From a size that's computed, as the plain card's is, so that its first frame is in the middle already.
    let top_left = content.center() - egui::vec2(width, height) / 2.0;
    let offset = top_left - ctx.screen_rect().left_top();
    card_panel(
        ctx,
        p,
        base_alpha,
        "blaze_door_card",
        Align2::LEFT_TOP,
        offset,
        room.height().max(120.0),
        PANEL_RADIUS,
        egui::Margin::ZERO,
        1.0,
        |ui| {
            ui.set_width(width);
            ui.set_max_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            let area = |ui: &mut egui::Ui, height: f32| {
                let size = egui::vec2(width, height);
                ui.allocate_exact_size(size, egui::Sense::hover()).0
            };
            let head = area(ui, HEADER_H);
            let semibold = FontFamily::Name(blaze_ui::SEMIBOLD.into());
            let title = FontId::new(TITLE_SIZE, semibold);
            let g = galley(ui, &card.format, title, p.text, f32::INFINITY);
            paint_vtext(ui, head.center().x - g.size().x / 2.0, head.center().y, &g);
            groove(ui, p);

            let top = area(ui, HEAD);
            let mut x = top.left() + PAD;
            if let Some((tex, w, h)) = door_art_texture(ctx) {
                let size = egui::vec2(ART, ART * h as f32 / w.max(1) as f32);
                let at = egui::pos2(x + ART / 2.0, top.center().y);
                let art = egui::Image::new((tex, size));
                let folder = egui::Rect::from_center_size(at, size);
                art.paint_at(ui, folder);
                // A padlock on its lower right corner, a little beyond it, as on the Mac.
                let padlock = card.contents.is_locked().then(|| padlock_texture(ctx));
                if let Some((tex, w, h)) = padlock.flatten() {
                    let wide = ART * 0.42;
                    let size = egui::vec2(wide, wide * h as f32 / w.max(1) as f32);
                    let corner = folder.right_bottom() + egui::Vec2::splat(ART * 0.05);
                    egui::Image::new((tex, size))
                        .paint_at(ui, egui::Rect::from_min_max(corner - size, corner));
                }
                x += ART + 12.0;
            }
            let beside = (top.right() - PAD - x).max(40.0);
            let name = middle_truncate(ui, &card.name, name_font.clone(), p.text, beside);
            let what = match &card.contents {
                Contents::Known(inside) if card.size.is_empty() => inside.what.clone(),
                Contents::Known(inside) => format!("{} · {}", inside.what, card.size),
                _ => card.size.clone(),
            };
            let what = middle_truncate(ui, &what, small_font.clone(), p.text_secondary, beside);
            let both = name.size().y + 3.0 + what.size().y;
            let y = top.center().y - both / 2.0;
            let below = y + name.size().y + 3.0;
            ui.painter().galley(egui::pos2(x, y), name, p.text);
            ui.painter()
                .galley(egui::pos2(x, below), what, p.text_secondary);

            if let (Some(part), Contents::Known(inside)) = (rooms.diz, &card.contents) {
                groove(ui, p);
                let block = area(ui, rooms.block - 1.0);
                if let Some(diz) = &inside.diz {
                    diz::show(ui, diz, part, block);
                }
            }

            if list > 0.0 {
                groove(ui, p);
                let body = area(ui, list - 1.0);
                let line = |n: usize| body.top() + AROUND + (n as f32 + 0.5) * LINE;
                let (left, right) = (body.left() + PAD, body.right() - PAD);
                for (n, row) in rows.iter().enumerate() {
                    let y = line(n);
                    let grey = p.text_secondary.gamma_multiply(0.75);
                    let (icon, tint) = match row.sign {
                        Sign::Folder => (Icon::Folder, Color32::from_rgb(0xE8, 0xB3, 0x3C)),
                        Sign::OtherFolder => (Icon::Folder, grey),
                        Sign::Photo => (Icon::Images, p.text_secondary),
                        Sign::Video => (Icon::Film, p.text_secondary),
                        Sign::Audio => (Icon::Waveform, p.text_secondary),
                        Sign::Document => (Icon::File, p.text_secondary),
                        Sign::Other => (Icon::File, grey),
                    };
                    let at = egui::pos2(left + 7.0, y);
                    let at = egui::Rect::from_center_size(at, egui::vec2(14.0, 14.0));
                    blaze_ui::icon::paint_tinted(ui, at, icon, tint);
                    let detail = galley(
                        ui,
                        &row.detail,
                        small_font.clone(),
                        p.text_secondary,
                        f32::INFINITY,
                    );
                    let (from, to) = (left + 22.0, right - detail.size().x);
                    paint_vtext(ui, to, y, &detail);
                    let ink = if row.sign.is_shown() { p.text } else { grey };
                    let room = (to - 10.0 - from).max(30.0);
                    let name = middle_truncate(ui, &row.name, row_font.clone(), ink, room);
                    paint_vtext(ui, from, y, &name);
                }
                if !more.is_empty() {
                    let g = galley(
                        ui,
                        &more,
                        small_font.clone(),
                        p.text_secondary,
                        f32::INFINITY,
                    );
                    paint_vtext(ui, left + 22.0, line(rows.len()), &g);
                }
                if let Some(note) = note {
                    // In two lines. `galley` is for names, and cuts what's too long for one.
                    let (font, room) = (row_font.clone(), right - left);
                    let g = ui.fonts(|f| f.layout(note.into(), font, p.text_secondary, room));
                    let top = body.center().y - g.size().y / 2.0;
                    ui.painter()
                        .galley(egui::pos2(left, top), g, p.text_secondary);
                }
            }

            if !opens {
                return;
            }
            let below = area(ui, button);
            let w = open_button_width(ui, "Open", &card.shortcut);
            let rect = egui::Rect::from_center_size(below.center(), egui::vec2(w, OPEN_BTN_H));
            let resp = ui.interact(rect, ui.id().with("open"), egui::Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let btn = if resp.hovered() {
                p.control_hover
            } else {
                p.control
            };
            let btn = Color32::from_rgba_unmultiplied(btn.r(), btn.g(), btn.b(), 255);
            let (icon, key) = (Icon::Archive, &card.shortcut);
            draw_open_button(ui, rect, p, icon, "Open", key, btn, 1.0);
            if resp.clicked() {
                actions.push(PanelAction::PlayPause);
            }
        },
    );
}

/// The session the playback bar belongs to: a film's, or a song's (task #179).
pub fn bar_session(core: &AppCore) -> u64 {
    match core.video_controls_session_id() {
        0 => core.audio_bar().map_or(0, |b| b.session.0),
        id => id,
    }
}

/// A song without a cover (task #179): what the core says about it, and its room.
#[derive(Clone, PartialEq)]
pub struct SongPanel {
    pub card: blaze_decode::SongCard,
    /// The cover's room in points: its height, and how far it is above the window's bottom.
    pub height: f32,
    pub bottom: f32,
}

/// What a recording says (task #305), in the room the core keeps for it between the cover and the waveform;
/// the Mac's `SongWordsView`. A cover zoomed in can reach under the words, so they have a soft edge in the
/// window's color.
fn song_words(
    ctx: &egui::Context,
    p: &Palette,
    content: egui::Rect,
    words: &blaze_app_core::app_core_impl::song_words::SongWords,
) {
    let font = FontId::new(words.font, FontFamily::Name(blaze_ui::SEMIBOLD.into()));
    let width = (content.width() - 48.0).clamp(100.0, 900.0);
    let room = egui::Rect::from_min_max(
        egui::pos2(
            content.center().x - width / 2.0,
            content.bottom() - words.bottom - words.height,
        ),
        egui::pos2(
            content.center().x + width / 2.0,
            content.bottom() - words.bottom,
        ),
    );
    egui::Area::new(egui::Id::new("blaze_song_words"))
        .order(egui::Order::Background)
        .fixed_pos(room.min)
        .interactable(false)
        .show(ctx, |ui| {
            let layout = |color: Color32| {
                let mut job = egui::text::LayoutJob::simple(
                    words.lines.join("\n"),
                    font.clone(),
                    color,
                    width,
                );
                job.halign = egui::Align::Center;
                ui.fonts(|f| f.layout_job(job))
            };
            let text = layout(p.text);
            let at = egui::pos2(room.center().x, room.center().y - text.size().y / 2.0);
            let edge = layout(p.page.gamma_multiply(0.8));
            for (dx, dy) in [(-1.5, 0.0), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5)] {
                ui.painter()
                    .galley(at + egui::vec2(dx, dy), edge.clone(), p.page);
            }
            ui.painter().galley(at, text, p.text);
        });
}

/// The card for a song without a cover (task #179), in the panels' style, where the cover would
/// be; the Mac's `SongCardView`. The rows go first when the room is low.
fn song_card(
    ctx: &egui::Context,
    p: &Palette,
    base_alpha: u8,
    content: egui::Rect,
    song: &SongPanel,
) {
    // Room for the longest Format row with its bit rate (#304): "Monkey's Audio, 1,012 kbps, 44.1 kHz,
    // 16-bit, stereo".
    const WIDTH: f32 = 460.0;
    const PAD: f32 = 20.0;
    const ICON: f32 = 68.0;
    const LABEL_W: f32 = 84.0;
    let card = &song.card;
    let width = WIDTH.min(content.width() - 2.0 * EDGE).max(200.0);
    let title_font = FontId::new(20.0, FontFamily::Name(blaze_ui::SEMIBOLD.into()));
    let artist_font = FontId::new(15.0, FontFamily::Proportional);
    let row_font = FontId::new(13.0, FontFamily::Proportional);
    let row_h = ctx.fonts(|f| f.row_height(&row_font));
    let head_h = ICON + 2.0 * PAD;
    let rows_h = if card.rows.is_empty() {
        0.0
    } else {
        1.0 + 2.0 * PAD + card.rows.len() as f32 * (row_h + 6.0) - 6.0
    };
    let with_rows = head_h + rows_h <= song.height;
    let card_h = head_h + if with_rows { rows_h } else { 0.0 };
    let room_bottom = content.bottom() - song.bottom;
    let room_top = room_bottom - song.height;
    let top = (room_top + (song.height - card_h) / 2.0).max(content.top() + EDGE);
    let top_left = egui::pos2(content.center().x - width / 2.0, top);
    let offset = top_left - ctx.screen_rect().left_top();
    sdf_window(
        ctx,
        p,
        base_alpha,
        "blaze_song_card",
        (Align2::LEFT_TOP, offset, song.height.max(head_h)),
        PANEL_RADIUS,
        egui::Margin::ZERO,
        1.0,
        Is::Picture,
        |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            // The icon tile, then the title and artist beside it.
            let (head, _) = ui.allocate_exact_size(egui::vec2(width, head_h), egui::Sense::hover());
            let tile = egui::Rect::from_min_size(
                head.left_top() + egui::vec2(PAD, PAD),
                egui::vec2(ICON, ICON),
            );
            ui.painter()
                .rect_filled(tile, PANEL_RADIUS - 6.0, p.control);
            let glyph = egui::Rect::from_center_size(
                tile.center() - egui::vec2(0.0, 9.0),
                egui::vec2(26.0, 26.0),
            );
            blaze_ui::icon::paint_tinted(ui, glyph, blaze_ui::icon::Icon::Waveform, p.accent);
            let fmt = galley(
                ui,
                &card.format,
                FontId::new(12.0, FontFamily::Name(blaze_ui::SEMIBOLD.into())),
                p.text,
                ICON - 8.0,
            );
            ui.painter().galley(
                egui::pos2(
                    tile.center().x - fmt.size().x / 2.0,
                    tile.bottom() - 8.0 - fmt.size().y,
                ),
                fmt,
                p.text,
            );
            let text_x = tile.right() + 18.0;
            let text_w = (head.right() - PAD - text_x).max(40.0);
            let title = galley(ui, &card.title, title_font.clone(), p.text, text_w);
            let artist = (!card.artist.is_empty()).then(|| {
                galley(
                    ui,
                    &card.artist,
                    artist_font.clone(),
                    p.text_secondary,
                    text_w,
                )
            });
            let block_h = title.size().y + artist.as_ref().map_or(0.0, |a| 3.0 + a.size().y);
            let mut y = tile.center().y - block_h / 2.0;
            let title_h = title.size().y;
            ui.painter().galley(egui::pos2(text_x, y), title, p.text);
            y += title_h + 3.0;
            if let Some(a) = artist {
                ui.painter()
                    .galley(egui::pos2(text_x, y), a, p.text_secondary);
            }
            if with_rows && !card.rows.is_empty() {
                groove(ui, p);
                let (body, _) =
                    ui.allocate_exact_size(egui::vec2(width, rows_h - 1.0), egui::Sense::hover());
                let mut y = body.top() + PAD;
                for (label, value) in &card.rows {
                    let l = galley(ui, label, row_font.clone(), p.text_secondary, LABEL_W);
                    let v = galley(
                        ui,
                        value,
                        row_font.clone(),
                        p.text,
                        width - 2.0 * PAD - LABEL_W - 12.0,
                    );
                    ui.painter()
                        .galley(egui::pos2(body.left() + PAD, y), l, p.text_secondary);
                    ui.painter().galley(
                        egui::pos2(body.left() + PAD + LABEL_W + 12.0, y),
                        v,
                        p.text,
                    );
                    y += row_h + 6.0;
                }
            }
        },
    );
}

/// The **failure card** (task #127): stands in for a file that can't be shown, so it never
/// looks like the app went blank. A sibling of [`door_card`], drawn from the same panel
/// primitives and centred the same way; the SwiftUI twin is `DecodeErrorView`.
fn failure_card(
    ctx: &egui::Context,
    p: &Palette,
    base_alpha: u8,
    content: egui::Rect,
    card: &FailureCard,
    actions: &mut Vec<PanelAction>,
) {
    /// The SwiftUI card's width, artwork and glyph sizes.
    const WIDTH: f32 = 264.0;
    const ART_PT: f32 = 176.0;
    const GLYPH_PT: f32 = 72.0;
    /// A locked PDF's page, shadow and all. The padlock on its corner comes on top of its width.
    const PAGE_PT: f32 = 156.0;
    const BODY_PAD: f32 = 16.0;
    const GAP: f32 = 12.0;
    const NAME_GAP: f32 = 4.0;

    let room = content.shrink(EDGE);
    let width = WIDTH.min(room.width().max(160.0));
    let text_w = width - 2.0 * BODY_PAD;
    let name_font = FontId::new(15.0, FontFamily::Proportional);
    let name_h = ctx.fonts(|f| f.row_height(&name_font));
    // Wrapped and centred, whatever its length: the reason is the point of the card.
    let reason = ctx.fonts(|f| {
        let mut job = egui::text::LayoutJob::simple(
            card.reason.clone(),
            FontId::new(DETAIL_SIZE, FontFamily::Proportional),
            panel_secondary(p),
            text_w,
        );
        job.halign = egui::Align::Center;
        // A missing codec's explanation is the fix, so it gets room to finish.
        job.wrap.max_rows = if card.store.is_some() { 6 } else { 4 };
        f.layout_job(job)
    });

    // As in `door_card`: place it from a computed size, so the first frame is already centred,
    // and let the artwork give way first when the window is cramped.
    let button_h = if card.unlock.is_some() || card.store.is_some() {
        GAP + OPEN_BTN_H
    } else {
        0.0
    };
    let chrome_h = HEADER_H + 1.0 + 2.0 * BODY_PAD + name_h + NAME_GAP + reason.size().y + button_h;
    let page = card.unlock.as_ref().and_then(|_| pdf_page_texture(ctx));
    // The burning photo means a damaged file; a missing codec isn't one.
    let art = (card.note.is_none() && card.store.is_none())
        .then(|| fire_art_texture(ctx))
        .flatten();
    let art_pt = if page.is_some() {
        PAGE_PT
    } else if art.is_some() {
        ART_PT
    } else {
        GLYPH_PT
    }
    .min(text_w)
    .min(room.height() - chrome_h - GAP);
    let show_art = art_pt > 32.0;
    let card_h = chrome_h + if show_art { art_pt + GAP } else { 0.0 };
    let top_left = content.center() - egui::vec2(width, card_h) / 2.0;
    card_panel(
        ctx,
        p,
        base_alpha,
        "blaze_failure_card",
        Align2::LEFT_TOP,
        top_left - ctx.screen_rect().left_top(),
        room.height().max(120.0),
        PANEL_RADIUS,
        egui::Margin::ZERO,
        1.0,
        |ui| {
            ui.set_width(width);
            ui.set_max_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(width, HEADER_H), egui::Sense::hover());
            let title = galley(
                ui,
                card.title(),
                FontId::new(TITLE_SIZE, FontFamily::Name(blaze_ui::SEMIBOLD.into())),
                p.text,
                f32::INFINITY,
            );
            paint_vtext(
                ui,
                rect.center().x - title.size().x / 2.0,
                rect.center().y,
                &title,
            );
            groove(ui, p);
            egui::Frame::none()
                .inner_margin(egui::Margin::same(BODY_PAD))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        if show_art {
                            let size = egui::Vec2::splat(art_pt);
                            if let Some((tex, w, h)) = page {
                                let size = egui::vec2(art_pt * w as f32 / h.max(1) as f32, art_pt);
                                // The padlock on its lower right corner, a little beyond it, as on an archive's folder.
                                // The two are centred together.
                                let beyond = art_pt * 0.045;
                                let (both, _) = ui.allocate_exact_size(
                                    size + egui::vec2(beyond, 0.0),
                                    egui::Sense::hover(),
                                );
                                let paper = egui::Rect::from_min_size(both.min, size);
                                egui::Image::new((tex, size)).paint_at(ui, paper);
                                if let Some((tex, w, h)) = padlock_texture(ctx) {
                                    let wide = art_pt * 0.33;
                                    let size = egui::vec2(wide, wide * h as f32 / w.max(1) as f32);
                                    let corner = both.right_bottom();
                                    let over = egui::Rect::from_min_max(corner - size, corner);
                                    picture_shadow(ui, tex, over);
                                    egui::Image::new((tex, size)).paint_at(ui, over);
                                }
                            } else if let Some((tex, _, _)) = art {
                                ui.add(egui::Image::new((tex, size)).fit_to_exact_size(size));
                            } else {
                                let icon = match (&card.unlock, card.note) {
                                    _ if card.store.is_some() => Icon::Film,
                                    (Some(_), _) => Icon::Lock,
                                    (None, Some(_)) => Icon::Info,
                                    (None, None) => Icon::Warning,
                                };
                                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                                blaze_ui::icon::paint_tinted(ui, rect, icon, panel_secondary(p));
                            }
                            ui.add_space(GAP);
                        }
                        let name =
                            middle_truncate(ui, &card.name, name_font.clone(), p.text, text_w);
                        ui.label(name);
                        ui.add_space(NAME_GAP);
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(text_w, reason.size().y),
                            egui::Sense::hover(),
                        );
                        // A centred galley is laid out around its own x = 0.
                        ui.painter()
                            .galley(rect.center_top(), reason.clone(), p.text);
                        if let Some(key) = &card.unlock {
                            ui.add_space(GAP);
                            let w = open_button_width(ui, "Unlock PDF", key);
                            if open_button(ui, p, Icon::Lock, "Unlock PDF", key, w) {
                                actions.push(PanelAction::PlayPause);
                            }
                        }
                        if let Some((url, key)) = &card.store {
                            ui.add_space(GAP);
                            let label = "Open Microsoft Store";
                            let w = open_button_width(ui, label, key);
                            if open_button(ui, p, Icon::Film, label, key, w) {
                                actions.push(PanelAction::OpenStore(url.clone()));
                            }
                        }
                    });
                });
        },
    );
}

/// The archive door's folder artwork.
fn door_art_texture(ctx: &egui::Context) -> Option<(egui::TextureId, u32, u32)> {
    let art = blaze_app_core::engine::door_artwork()?;
    Some(art_texture(ctx, "blaze_door_art", art))
}

/// A small soft shadow in the shape of a picture with clear parts, as the Mac's cards have: it, in black and very faint, nine times within a point and a half. Together they are 42 % black.
fn picture_shadow(ui: &egui::Ui, tex: egui::TextureId, at: egui::Rect) {
    const BLUR: f32 = 1.5;
    let faint = egui::Color32::from_black_alpha(15);
    let image = egui::Image::new((tex, at.size())).tint(faint);
    for (x, y) in [-1.0, 0.0, 1.0]
        .into_iter()
        .flat_map(|y| [-1.0, 0.0, 1.0].map(|x| (x, y)))
    {
        // The corners of the square aren't farther away than its sides.
        let off = egui::vec2(x, y) * if x * y == 0.0 { BLUR } else { BLUR * 0.71 };
        image.paint_at(ui, at.translate(off + egui::vec2(0.0, 1.0)));
    }
}

/// The page of a PDF that asks for its password.
fn pdf_page_texture(ctx: &egui::Context) -> Option<(egui::TextureId, u32, u32)> {
    let art = blaze_app_core::engine::pdf_page_artwork()?;
    Some(art_texture(ctx, "blaze_pdf_page_art", art))
}

/// The padlock on the folder of an archive with something encrypted, and on a locked PDF's page.
fn padlock_texture(ctx: &egui::Context) -> Option<(egui::TextureId, u32, u32)> {
    let art = blaze_app_core::engine::padlock_artwork()?;
    Some(art_texture(ctx, "blaze_padlock_art", art))
}

/// The burning-photo artwork on the card for a file that can't be shown.
fn fire_art_texture(ctx: &egui::Context) -> Option<(egui::TextureId, u32, u32)> {
    let art = blaze_app_core::engine::decode_error_artwork()?;
    Some(art_texture(ctx, "blaze_fire_art", art))
}

/// Card artwork as an egui texture — uploaded **once** per context.
///
/// The pixels come from the core (one decode for the process); this caches the upload in
/// egui's own texture manager, keyed by name, so a folder of forty doors uploads nothing
/// after the first. The callers give `None` if the art can't be decoded — the card then
/// degrades to text and a button rather than vanishing.
fn art_texture(
    ctx: &egui::Context,
    key: &'static str,
    art: &blaze_decode::DecodedImage,
) -> (egui::TextureId, u32, u32) {
    let id = egui::Id::new(key);

    // Read → load → insert, each as its own context access. **Never** call `load_texture`
    // inside `data_mut`: `data_mut` holds a write lock on the whole `Context`, and
    // `load_texture` re-enters it to reach the texture manager. egui's lock is not
    // reentrant, so that deadlocks the event loop the instant the first door renders —
    // which is exactly what it did (owner: "the app freezes and effectively crashes").
    // `blaze_ui::icon::texture` had this right all along; this is the same shape.
    let handle = match ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        Some(h) => h,
        None => {
            let img = egui::ColorImage::from_rgba_unmultiplied(
                [art.width as usize, art.height as usize],
                &art.pixels,
            );
            let h = ctx.load_texture(key, img, egui::TextureOptions::LINEAR);
            ctx.data_mut(|d| d.insert_temp(id, h.clone()));
            h
        }
    };
    (handle.id(), art.width, art.height)
}

/// The play hint: a `[icon] Play [P]` button (the welcome button design, translucent so it
/// reads over a photo), bottom-center **above the info line**, at the shell-computed fade
/// `alpha`. Reports hover (to pin the fade) and a click (to play). `info_h` is the info line's
/// pill height (0 when it's hidden) — the hint's bottom sits `EDGE` above the line's top.
fn play_hint_panel(
    ctx: &egui::Context,
    p: &Palette,
    base_alpha: u8,
    (photo, info_h): (egui::Rect, f32),
    frame: &PlayHintFrame,
    actions: &mut Vec<PanelAction>,
) {
    // Bottom offset: EDGE above the info line's top (= 2·EDGE + info height), or EDGE when the
    // line is hidden — so the hint→line and line→bottom gaps both equal EDGE (SwiftUI parity).
    let bottom = if info_h > 0.0 {
        2.0 * EDGE + info_h
    } else {
        EDGE
    };
    let (icon, label) = match frame.kind {
        1 => (Icon::LivePhoto, "Play"),
        3 => (Icon::File, "Open"),
        9 => (Icon::TableList, "Contents"),
        5 => (Icon::MainFeature, "Play Main Feature"),
        6 => (Icon::Play, "Play Next Title"),
        4 => (Icon::Spin, "Spin"), // a 3D model's turntable (task #153)
        _ => (Icon::Play, "Play"),
    };
    // In the middle of the picture's part of the window, as the info line is: Browse lies over the rest.
    egui::Area::new(egui::Id::new("blaze_play_hint"))
        .anchor(
            Align2::CENTER_BOTTOM,
            in_photo(ctx, photo, Align2::CENTER_BOTTOM, egui::vec2(0.0, -bottom)),
        )
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            ui.set_opacity(frame.alpha);
            let mut hovered = false;
            let mut button = |ui: &mut egui::Ui, icon, label: &str, key: &str, w: f32, action| {
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(w, OPEN_BTN_H), egui::Sense::click());
                if resp.hovered() {
                    hovered = true;
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let base = if resp.hovered() {
                    p.control_hover
                } else {
                    p.control
                };
                let fill =
                    Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), base_alpha);
                draw_open_button(ui, rect, p, icon, label, key, fill, frame.alpha);
                if resp.clicked() {
                    actions.push(action)
                }
            };
            let play = open_button_width(ui, label, &frame.shortcut);
            let gap = ui.spacing().item_spacing.x;
            let browse = frame.browse.as_ref().and_then(|(label, key)| {
                let room = photo.width() - 2.0 * EDGE - play - gap;
                [label.as_str(), "Browse"].into_iter().find_map(|text| {
                    let w = open_button_width(ui, text, key);
                    (w <= room).then_some((text, key, w))
                })
            });
            ui.set_width(play + browse.map_or(0.0, |(_, _, w)| gap + w));
            ui.horizontal(|ui| {
                button(
                    ui,
                    icon,
                    label,
                    &frame.shortcut,
                    play,
                    if frame.kind == 6 {
                        PanelAction::DispatchAction(Action::SkipNext)
                    } else {
                        PanelAction::PlayPause
                    },
                );
                if let Some((label, key, width)) = browse {
                    button(
                        ui,
                        Icon::Images,
                        label,
                        key,
                        width,
                        PanelAction::DispatchAction(Action::Thumbnails),
                    );
                }
            });
            actions.push(PanelAction::PlayHintHover(hovered));
        });
}

// ── Shared chrome ────────────────────────────────────────────────────────────

/// The panel surface base fill (before translucency) — a frosted-material stand-in,
/// lifted above `page`/`card` so text stays high-contrast over a photo (dark mode's
/// `card` at 0x2b reads too murky through the translucency).
fn panel_surface(p: &Palette) -> Color32 {
    panel_surface_of(p.dark)
}

fn panel_surface_of(dark: bool) -> Color32 {
    if dark {
        Color32::from_gray(0x33)
    } else {
        Color32::from_gray(0xf8)
    }
}

/// Show a chrome-free panel `Window` whose background is a crisp **SDF** rounded rect (fill +
/// hairline border + shadow) instead of egui's tessellated `Frame` — the same look as
/// [`panel_frame`] but with analytic, resolution-independent corners. Two shape slots are
/// reserved at the top of the window's layer and backfilled (shadow, then fill + border) once
/// the window rect is known, so they land *behind* the content. The panels ignore the
/// response, so this returns nothing.
#[allow(clippy::too_many_arguments)]
fn sdf_panel(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    id: &str,
    anchor: Align2,
    offset: egui::Vec2,
    max_h: f32,
    radius: f32,
    margin: egui::Margin,
    fade: f32,
    content: impl FnOnce(&mut egui::Ui),
) {
    let place = (anchor, offset, max_h);
    sdf_window(
        ctx,
        p,
        alpha,
        id,
        place,
        radius,
        margin,
        fade,
        Is::Panel,
        content,
    );
}

/// [`sdf_panel`] for a card that stands in for the photo. It's there at once, as a photo is (the owner).
#[allow(clippy::too_many_arguments)]
fn card_panel(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    id: &str,
    anchor: Align2,
    offset: egui::Vec2,
    max_h: f32,
    radius: f32,
    margin: egui::Margin,
    fade: f32,
    content: impl FnOnce(&mut egui::Ui),
) {
    let place = (anchor, offset, max_h);
    sdf_window(
        ctx,
        p,
        alpha,
        id,
        place,
        radius,
        margin,
        fade,
        Is::Card,
        content,
    );
}

/// What a window over the picture is.
#[derive(Clone, Copy, PartialEq)]
enum Is {
    /// egui fades its contents in, as it does with every window.
    Panel,
    /// It stands in for the photo, so it's whole from its first frame on. With the fade it would be an empty card for 80 ms.
    Card,
    /// Part of the picture, such as a song's card, or its waveform over a large cover. Clicks and the wheel go through to the canvas.
    Picture,
}

/// [`sdf_panel`], for whatever looks like one.
#[allow(clippy::too_many_arguments)]
fn sdf_window(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    id: &str,
    (anchor, offset, max_h): (Align2, egui::Vec2, f32),
    radius: f32,
    margin: egui::Margin,
    fade: f32,
    is: Is,
    content: impl FnOnce(&mut egui::Ui),
) {
    let shown = egui::Window::new(id)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .movable(false)
        .interactable(is != Is::Picture)
        .fade_in(is != Is::Card)
        .anchor(anchor, offset)
        .max_height(max_h)
        .frame(egui::Frame::none().inner_margin(margin))
        .show(ctx, |ui| {
            // Mid-fade (the tree/inspector show-hide ramp): scale everything the
            // content paints and keep frames coming until the ramp lands.
            if fade < 1.0 {
                ui.set_opacity(fade.clamp(0.0, 1.0));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(16));
            }
            let shadow = ui.painter().add(egui::Shape::Noop);
            let bg = ui.painter().add(egui::Shape::Noop);
            content(ui);
            // Capture the *actual* content bounds this frame. egui's auto-sized Window caches
            // its rect and updates it a frame late, so when a panel's content grows every frame
            // — the folder tree while a scan streams rows in — `response.rect` lags behind and a
            // background sized to it ends above the last rows (they bleed past the panel). The
            // live content rect doesn't lag, so we union the two below.
            let measured_only = ui.is_sizing_pass();
            (shadow, bg, ui.min_rect(), ui.clip_rect(), measured_only)
        });
    let Some(shown) = shown else {
        return;
    };
    let Some((shadow_idx, bg_idx, content_rect, clip, measured_only)) = shown.inner else {
        return;
    };
    let cut = settle(ctx, id, content_rect, clip);
    if is == Is::Card && (measured_only || cut) {
        // egui only measures a window that's new, and cuts off one that has grown. For a frame that would be an empty card, or one without its
        // last rows. So it's laid out once more before anybody sees it.
        ctx.request_discard("a card's size");
    }
    // Enclose whichever is larger: the window's (possibly stale) frame or the real content.
    let rect = shown.response.rect.union(content_rect);
    let painter = ctx.layer_painter(shown.response.layer_id);
    // The backfilled shadow + SDF background bypass the Ui's opacity (they're
    // set on the layer painter after the fact) — scale their colors by the
    // fade explicitly so the whole panel dissolves as one.
    painter.set(
        shadow_idx,
        egui::epaint::Shadow {
            offset: egui::vec2(0.0, 5.0),
            blur: 18.0,
            spread: 0.0,
            color: Color32::from_black_alpha(70).gamma_multiply(fade),
        }
        .as_shape(rect, Rounding::same(radius)),
    );
    let fill = panel_surface(p);
    painter.set(
        bg_idx,
        crate::sdf_rect::round_rect_shape(
            rect,
            radius,
            Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), alpha)
                .gamma_multiply(fade),
            1.0,
            separator(p).gamma_multiply(fade),
        ),
    );
}

/// How many frames in a row a panel may ask for another one while its window and its contents disagree on its size.
const SETTLE_FRAMES: u8 = 3;

/// One more frame while a panel's contents were cut off by its window. egui's auto-sized window takes its size a frame
/// late and clips the contents to the size it had, and the overlay draws only when asked, so after the window was made
/// smaller and then larger, the next archive card lacked its last rows and its Open button until the mouse moved (Armin,
/// 3 of 3 with a resize, 0 of 181 without). A panel whose size never settles stops asking after [`SETTLE_FRAMES`].
/// Whether they were cut off and it has asked.
fn settle(ctx: &egui::Context, id: &str, content: egui::Rect, clip: egui::Rect) -> bool {
    let cut = (content.max - clip.max).max(clip.min - content.min);
    let key = egui::Id::new(("blaze_settle", id));
    let asked = ctx.data(|d| d.get_temp::<u8>(key)).unwrap_or(0);
    if cut.x > 1.0 || cut.y > 1.0 {
        if asked < SETTLE_FRAMES {
            ctx.data_mut(|d| d.insert_temp(key, asked + 1));
            ctx.request_repaint();
            return true;
        }
    } else if asked != 0 {
        ctx.data_mut(|d| d.insert_temp(key, 0u8));
    }
    false
}

/// The opaque stand-in for `.secondary` used on icons / labels / ✕ so they stay legible
/// over the translucent material (SwiftUI `Color.panelSecondary`). The dark value is lifted
/// (was 163 / white 0.64) so secondary text keeps enough contrast over a bright photo behind
/// the translucent panels — the scan pill's count / sub-folder was the worst case.
fn panel_secondary(p: &Palette) -> Color32 {
    if p.dark {
        Color32::from_gray(190) // white 0.745
    } else {
        Color32::from_gray(107) // white 0.42
    }
}

/// A 1px groove divider (SwiftUI `Color.primary.opacity(0.08)`).
fn separator(p: &Palette) -> Color32 {
    if p.dark {
        Color32::from_white_alpha(28)
    } else {
        Color32::from_black_alpha(28)
    }
}

/// The `quaternary`-style fill for keycaps / count badges / the tab track.
fn quaternary(p: &Palette) -> Color32 {
    if p.dark {
        Color32::from_white_alpha(28)
    } else {
        Color32::from_black_alpha(20)
    }
}

/// Fixed height of a panel header row — the title/tabs and the ✕/copy buttons are
/// vertically centered inside it, so the top and bottom gaps match (systematized across
/// the tree, Help, and the Inspector so no panel hand-rolls a taller/looser header).
const HEADER_H: f32 = 34.0;
/// Left/right inset of a header row.
const HEADER_PAD_H: f32 = 14.0;
/// The header title type size (semibold).
const TITLE_SIZE: f32 = 13.5;

/// Allocate the header row and place the right-hand ✕ (and optional copy) buttons — both
/// drawn geometrically, so they're truly vertically centered (no font-box drift). Returns
/// the header rect, its vertical center `cy`, the `x` where the right controls begin (so
/// left content stops there), and `(copy_clicked, close_clicked)`. The one place header
/// geometry lives; every panel builds its header on it.
fn header_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    copy_tooltip: Option<&str>,
) -> (egui::Rect, f32, f32, bool, bool) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), HEADER_H),
        egui::Sense::hover(),
    );
    let cy = rect.center().y;
    let icon = 20.0;
    let mut cx = rect.right() - HEADER_PAD_H - icon / 2.0;
    let close_rect = sq(cx, cy, icon);
    let close_resp = icon_hit(ui, close_rect, "hdr_close", "Close");
    draw_x(ui.painter(), close_rect, icon_tone(close_resp.hovered(), p));
    let mut copy = false;
    cx -= icon + 4.0;
    if let Some(tip) = copy_tooltip {
        let copy_rect = sq(cx, cy, icon);
        let copy_resp = icon_hit(ui, copy_rect, "hdr_copy", tip).on_hover_text(tip);
        draw_copy(
            ui.painter(),
            copy_rect,
            panel_surface(p),
            icon_tone(copy_resp.hovered(), p),
        );
        copy = copy_resp.clicked();
        cx -= icon + 4.0;
    }
    (rect, cy, cx - icon / 2.0, copy, close_resp.clicked())
}

/// A titled panel header (the tree / Help): `title` on the left (optically v-centered), ✕
/// (and optional copy) pinned right. Returns `(copy_clicked, close_clicked)`.
fn panel_header(
    ui: &mut egui::Ui,
    p: &Palette,
    title: &str,
    copy_tooltip: Option<&str>,
) -> (bool, bool) {
    let (rect, cy, _controls_left, copy, close) = header_bar(ui, p, copy_tooltip);
    let g = galley(
        ui,
        title,
        FontId::new(TITLE_SIZE, FontFamily::Name(blaze_ui::SEMIBOLD.into())),
        p.text,
        f32::INFINITY,
    );
    paint_vtext(ui, rect.left() + HEADER_PAD_H, cy, &g);
    (copy, close)
}

// ── Vertical text centering ─────────────────────────────────────────────────────────────────
// Hand-placed text beside a drawn icon goes through `blaze_ui::paint_vtext`, which centers the
// text's capitals on the row the icon is centered on. It lives in blaze-ui so the shell and the
// blaze-ui components (the path bar) share one measured rule; see `blaze_ui::cap_center`.

/// A single-line galley for `text`, ellipsis-truncated to `max_w` (`f32::INFINITY` = none).
/// The color is baked in; paint it with [`paint_vtext`].
fn galley(
    ui: &egui::Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_w: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat {
            font_id: font,
            color,
            ..Default::default()
        },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: max_w,
        max_rows: 1,
        overflow_character: Some('…'),
        ..Default::default()
    };
    ui.fonts(|f| f.layout_job(job))
}

/// Paint galley `g` with its **ink** (mesh) bounds centered on `c`, both axes — used for the
/// codec badge, where the text is centered in a box both ways rather than set beside an icon,
/// so its `JPEG` / `BMP` sits dead-center.
fn paint_text_centered(ui: &egui::Ui, c: egui::Pos2, g: &std::sync::Arc<egui::Galley>) {
    let pos = c - g.mesh_bounds.center().to_vec2();
    ui.painter().galley(pos, g.clone(), Color32::PLACEHOLDER);
}

/// A hoverable drawn-icon color.
fn icon_tone(hovered: bool, p: &Palette) -> Color32 {
    if hovered {
        p.text
    } else {
        panel_secondary(p)
    }
}

/// Interact with a square icon button at `rect` (pointer cursor on hover). The caller draws
/// the glyph into the same rect with a `draw_*` helper — so geometry (and thus vertical
/// centering) is the caller's, not egui's. `salt` must be unique within the panel (include
/// the row path for per-row buttons, or egui reports an ID clash).
fn icon_hit(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    salt: impl std::hash::Hash,
    name: &str,
) -> egui::Response {
    let resp = ui.interact(rect, ui.id().with(salt), egui::Sense::click());
    // An icon has no words of its own: a screen reader is told what it does (task #416).
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// A tab, for a screen reader: its name, and whether it's the one shown (task #416). The tab bars draw their own segments.
fn named_tab(ui: &egui::Ui, resp: &egui::Response, label: &str, selected: bool) {
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    ui.ctx().accesskit_node_builder(resp.id, |b| {
        b.set_role(egui::accesskit::Role::Tab);
        b.set_selected(selected);
    });
}

/// A square rect of side `s` centered on `(cx, cy)`.
fn sq(cx: f32, cy: f32, s: f32) -> egui::Rect {
    egui::Rect::from_center_size(egui::pos2(cx, cy), egui::vec2(s, s))
}

/// Draw a ✕ into `rect`.
fn draw_x(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let r = rect.shrink(rect.width() * 0.28);
    let s = Stroke::new(1.6_f32, color);
    painter.line_segment([r.left_top(), r.right_bottom()], s);
    painter.line_segment([r.right_top(), r.left_bottom()], s);
}

/// Draw a copy (two-documents) glyph into `rect`; `bg` fills the front sheet so the overlap
/// reads.
fn draw_copy(painter: &egui::Painter, rect: egui::Rect, bg: Color32, color: Color32) {
    let s = Stroke::new(1.3_f32, color);
    let back = egui::Rect::from_min_size(rect.min + egui::vec2(7.0, 3.0), egui::vec2(9.0, 11.0));
    let front = egui::Rect::from_min_size(rect.min + egui::vec2(3.0, 6.0), egui::vec2(9.0, 11.0));
    painter.rect_stroke(back, Rounding::same(2.0), s);
    painter.rect_filled(front, Rounding::same(2.0), bg);
    painter.rect_stroke(front, Rounding::same(2.0), s);
}

/// Draw a disclosure chevron into `rect` — right (collapsed) / down (expanded).
fn draw_chevron(painter: &egui::Painter, rect: egui::Rect, color: Color32, expanded: bool) {
    let c = rect.center();
    let s = 4.4;
    let pts = if expanded {
        vec![
            egui::pos2(c.x - s, c.y - s * 0.6),
            egui::pos2(c.x + s, c.y - s * 0.6),
            egui::pos2(c.x, c.y + s * 0.9),
        ]
    } else {
        vec![
            egui::pos2(c.x - s * 0.6, c.y - s),
            egui::pos2(c.x + s * 0.9, c.y),
            egui::pos2(c.x - s * 0.6, c.y + s),
        ]
    };
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// Draw an up-left arrow (go-to-parent) into `rect`.
fn draw_up_arrow(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let r = rect.shrink(rect.width() * 0.22);
    let s = Stroke::new(1.6_f32, color);
    let tip = r.left_top();
    painter.line_segment([r.right_bottom(), tip], s);
    let a = 5.0;
    painter.line_segment([tip, egui::pos2(tip.x + a, tip.y)], s);
    painter.line_segment([tip, egui::pos2(tip.x, tip.y + a)], s);
}

/// A thin groove line spanning the panel width.
fn groove(ui: &mut egui::Ui, p: &Palette) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, separator(p));
}

/// The usable height for a scrolling panel body: the screen height minus the top+bottom
/// edge insets and the panel's own chrome height.
/// The tallest a whole panel may grow before it must scroll: the window height minus the
/// top+bottom edge insets. Applied as the `egui::Window`'s `max_height` (capping the
/// *window*, not a ScrollArea inside an auto-sizing window — that mis-measures and leaves
/// the panel far shorter than the space allows, task #54 #2).
fn panel_max_height(photo: egui::Rect, floor: f32, duck: f32) -> f32 {
    (photo.height() - 2.0 * EDGE - duck).max(floor)
}

/// A scroll body that fits its content up to `max_h`, then scrolls — usable inside an
/// auto-sizing `egui::Window` (where a plain `ScrollArea` can't measure its own available
/// height and so collapses far shorter than the space allows, task #54 #2). It remembers
/// the content height (keyed by `id`) and sizes to it the next frame, requesting a repaint
/// so the one-frame settle is instant. Also drops blaze_ui's 32px control-height minimum so
/// dense rows hug their content.
fn scroll_body<R>(
    ui: &mut egui::Ui,
    id: &str,
    max_h: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let mem = egui::Id::new(("blaze_scroll_h", id));
    let measured = ui.ctx().data(|d| d.get_temp::<f32>(mem));
    let h = measured.map(|m| m.min(max_h)).unwrap_or(max_h).max(60.0);
    // egui's ScrollArea clips its content to the viewport *expanded by*
    // `Visuals::clip_rect_margin` (3px default) — meant to keep edge shadows/focus
    // rings from being cut inside a padded container. These panel bodies run flush
    // against the panel background's edge, so that margin let every scrolled-out row
    // paint a 3px sliver *outside* the panel — over the header above and the photo
    // below (the tree/Inspector "bleed", task #54). Clip exactly at the viewport.
    ui.visuals_mut().clip_rect_margin = 0.0;
    let out = egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .max_height(h)
        .min_scrolled_height(h)
        .show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 0.0;
            add(ui)
        });
    let content = out.content_size.y;
    if measured.is_none_or(|m| (m - content).abs() > 0.5) {
        ui.ctx().data_mut(|d| d.insert_temp(mem, content));
        ui.ctx().request_repaint();
    }
    out.inner
}

/// `count` rows of one height in a scroll area. Only those in sight are laid out and painted, and the others get their
/// room (task #311): a folder can have many thousands.
fn rows_in_sight(
    ui: &mut egui::Ui,
    count: usize,
    height: f32,
    mut row: impl FnMut(&mut egui::Ui, usize),
) {
    let gap = ui.spacing().item_spacing.y;
    let (top, sight) = (ui.cursor().top(), ui.clip_rect());
    let row_at = |y: f32| ((y - top) / (height + gap)).max(0.0) as usize;
    let first = row_at(sight.top()).min(count);
    let end = (row_at(sight.bottom()) + 1).clamp(first, count);
    let room = |ui: &mut egui::Ui, rows: usize| {
        if rows > 0 {
            let all = rows as f32 * (height + gap) - gap;
            ui.allocate_space(egui::vec2(ui.available_width(), all));
        }
    };
    room(ui, first);
    (first..end).for_each(|i| row(ui, i));
    room(ui, count - end);
}

// ── Help panel ───────────────────────────────────────────────────────────────

fn help_panel(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    (photo, duck): (egui::Rect, f32),
    help: &HelpPanel,
    actions: &mut Vec<PanelAction>,
) {
    // Help is centered (not top-anchored), so it doesn't move for the menu bar. It's the
    // tallest panel (the long "Files & App" section), so give it a smaller top/bottom
    // breathing margin than the corner panels' `EDGE` — otherwise 2·EDGE (48px) plus the
    // menu-bar strip leaves too little for the content and it clips at ordinary window
    // heights. `HELP_EDGE` still keeps it off the very edges; `scroll_body` handles any
    // remaining overflow on a genuinely short window.
    let max_h = (ctx.screen_rect().height() - 2.0 * HELP_EDGE - duck).max(220.0);
    sdf_panel(
        ctx,
        p,
        alpha,
        "blaze_help",
        Align2::CENTER_CENTER,
        // In the middle of the picture's part of the window, across: Browse lies over the rest. Up and down it keeps to the
        // window's middle, as above.
        egui::vec2(
            in_photo(ctx, photo, Align2::CENTER_CENTER, egui::Vec2::ZERO).x,
            0.0,
        ),
        max_h,
        PANEL_RADIUS,
        egui::Margin::ZERO,
        1.0,
        |ui| {
            ui.set_width(HELP_WIDTH);
            ui.set_max_width(HELP_WIDTH);
            ui.spacing_mut().item_spacing.y = 0.0;
            let (_, close) = panel_header(ui, p, "Keyboard Shortcuts", None);
            if close {
                actions.push(PanelAction::CloseHelp);
            }
            groove(ui, p);
            scroll_body(ui, "help", max_h - HEADER_H, |ui| {
                egui::Frame::none()
                    .inner_margin(egui::Margin::symmetric(18.0, 10.0))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 10.0;
                        ui.hyperlink_to("Full Documentation ↗", documentation::INDEX);
                        if let Some(guide) = help.guide {
                            let (label, url) = guide.link();
                            ui.hyperlink_to(label, url);
                        }
                        for section in &help.sections {
                            help_section(ui, p, section);
                        }
                    });
            });
        },
    );
}

fn help_section(ui: &mut egui::Ui, p: &Palette, section: &blaze_app_core::panels::HelpSection) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0; // heading bar → columns
                                               // The *real* content width — `available_width` when the body scrolls has the scrollbar
                                               // already subtracted, so the bar and the right column's keycaps share one right edge
                                               // (capped at the no-scrollbar width so an unbounded auto-size can't grow the panel).
        let content_w = ui.available_width().min(HELP_WIDTH - 2.0 * 18.0);
        // Section heading: a tint bar spanning exactly the content box — left edge on the
        // descriptions, right edge on the keycaps — with the heading text left-aligned to the
        // descriptions and v-centered (the systematized `paint_vtext`).
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(content_w, HELP_SECTION_H), egui::Sense::hover());
        crate::sdf_rect::round_rect(ui, rect, 6.0, quaternary(p), 0.0, Color32::TRANSPARENT);
        let hg = galley(
            ui,
            &section.title,
            FontId::new(HELP_TEXT_SIZE, FontFamily::Name(blaze_ui::SEMIBOLD.into())),
            p.text,
            f32::INFINITY,
        );
        paint_vtext(ui, rect.left() + HELP_TEXT_PAD, rect.center().y, &hg);
        // Two balanced columns (a simple even split reads like SwiftUI's column-major at this
        // size).
        let col_w = (content_w - 28.0) / 2.0;
        let rows = &section.rows;
        let mid = rows.len().div_ceil(2);
        ui.horizontal_top(|ui| {
            // Zero egui's inter-item gap so the only spacing is the explicit 28px below — else
            // the right column (and its right-aligned keycaps) sits `item_spacing.x` past
            // `content_w` while the section bar stops at `content_w`, so their right edges drift.
            ui.spacing_mut().item_spacing.x = 0.0;
            help_column(ui, p, &rows[..mid], col_w);
            ui.add_space(28.0);
            help_column(ui, p, &rows[mid..], col_w);
        });
    });
}

fn help_column(ui: &mut egui::Ui, p: &Palette, rows: &[(String, String)], width: f32) {
    // Force a vertical layout: the parent is a `horizontal_top` (the two columns), and a
    // plain `allocate_ui` would inherit that direction and lay the rows out side by side.
    ui.allocate_ui_with_layout(
        egui::vec2(width, 0.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 2.0; // tight — rows are fixed-height
            ui.spacing_mut().interact_size.y = 0.0; // drop blaze_ui's 32px control-height minimum
            for (label, shortcut) in rows {
                help_row(ui, p, label, shortcut, width);
            }
        },
    );
}

/// One shortcut row, laid out by hand so the description text, the keycaps, and the "/"
/// separators all share one vertical center: description left (truncated), keycaps
/// right-aligned.
fn help_row(ui: &mut egui::Ui, p: &Palette, label: &str, shortcut: &str, col_w: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(col_w, HELP_ROW_H), egui::Sense::hover());
    let cy = rect.center().y;
    let keys_w = draw_keycaps(ui, p, shortcut, Color32::TRANSPARENT, rect.right(), cy, 1.0);
    // Match the section heading's small left pad so headings and descriptions align.
    let avail = (rect.width() - HELP_TEXT_PAD - keys_w - 8.0).max(20.0);
    let g = galley(
        ui,
        label,
        FontId::new(HELP_TEXT_SIZE, FontFamily::Proportional),
        p.text,
        avail,
    );
    paint_vtext(ui, rect.left() + HELP_TEXT_PAD, cy, &g);
}

/// Tokenize a shortcut string: `Some(cap)` = one keycap's text, `None` = a "/" separator
/// between alternatives. A **chord** (an alternative carrying a modifier — the mac ⇧⌘⌥⌃
/// glyphs or a Windows "Shift+…") stays ONE keycap so the modifier stays glued to its key
/// (⇧R, not ⇧ · R); a modifier-less alternative (the Pan arrows) splits into one cap per key.
fn keycap_tokens(shortcut: &str) -> Vec<Option<String>> {
    let is_chord = |alt: &str| alt.contains(['\u{21e7}', '\u{2318}', '\u{2325}', '\u{2303}', '+']);
    let mut tokens: Vec<Option<String>> = Vec::new();
    for (gi, alt) in shortcut.split(" / ").enumerate() {
        if gi > 0 {
            tokens.push(None);
        }
        let alt = alt.trim();
        if is_chord(alt) {
            tokens.push(Some(alt.to_string()));
        } else {
            tokens.extend(alt.split_whitespace().map(|k| Some(k.to_string())));
        }
    }
    tokens
}

/// The pixel width [`draw_keycaps`] would use for `shortcut` (0 if empty), without drawing —
/// so the welcome buttons can be sized to equal width before layout.
fn keycaps_width(ui: &egui::Ui, shortcut: &str) -> f32 {
    if shortcut.trim().is_empty() {
        return 0.0;
    }
    let tokens = keycap_tokens(shortcut);
    let key_font = FontId::new(HELP_KEY_SIZE, FontFamily::Proportional);
    let text_w = |s: &str| {
        galley(ui, s, key_font.clone(), Color32::PLACEHOLDER, f32::INFINITY)
            .size()
            .x
    };
    let sum: f32 = tokens
        .iter()
        .map(|t| match t {
            Some(cap) => text_w(cap) + 14.0,
            None => text_w("/") + 2.0,
        })
        .sum();
    sum + 5.0 * tokens.len().saturating_sub(1) as f32
}

/// Draw a shortcut's keycaps (and "/" separators) **right-aligned** ending at `right_x`,
/// v-centered on `cy`. Returns the total width used. A shortcut is groups split on " / ",
/// each group's keys split on whitespace. A keycap lets some of what's behind it through: `on` is
/// painted under each, so one on the bare canvas can look like one on a button.
fn draw_keycaps(
    ui: &mut egui::Ui,
    p: &Palette,
    shortcut: &str,
    on: Color32,
    right_x: f32,
    cy: f32,
    fade: f32,
) -> f32 {
    if shortcut.trim().is_empty() {
        return 0.0;
    }
    let tokens = keycap_tokens(shortcut);
    let gap = 5.0;
    let key_font = FontId::new(HELP_KEY_SIZE, FontFamily::Proportional);
    let (bg, key_col) = badge_colors(p);
    // The keycap's fill + border are SDF-shader shapes, so — like the pill itself — they don't
    // fade through `set_opacity`; bake `fade` in (1.0 for the static help panel).
    let bg = mul_alpha(bg, fade);
    let border = mul_alpha(separator(p), fade);
    let text_w = |ui: &egui::Ui, s: &str| {
        galley(ui, s, key_font.clone(), Color32::PLACEHOLDER, f32::INFINITY)
            .size()
            .x
    };
    let widths: Vec<f32> = tokens
        .iter()
        .map(|t| match t {
            Some(cap) => text_w(ui, cap) + 14.0,
            None => text_w(ui, "/") + 2.0,
        })
        .collect();
    let total = widths.iter().sum::<f32>() + gap * tokens.len().saturating_sub(1) as f32;
    let mut x = right_x - total;
    for (t, w) in tokens.iter().zip(&widths) {
        match t {
            Some(cap) => {
                let rect = egui::Rect::from_min_size(
                    egui::pos2(x, cy - HELP_KEYCAP_H / 2.0),
                    egui::vec2(*w, HELP_KEYCAP_H),
                );
                if on != Color32::TRANSPARENT {
                    crate::sdf_rect::round_rect(ui, rect, KEYCAP_RADIUS, on, 0.0, on);
                }
                crate::sdf_rect::round_rect(ui, rect, KEYCAP_RADIUS, bg, 1.0, border);
                let g = galley(ui, cap, key_font.clone(), key_col, f32::INFINITY);
                paint_vtext(ui, rect.center().x - g.size().x / 2.0, cy, &g);
            }
            None => {
                let g = galley(ui, "/", key_font.clone(), panel_secondary(p), f32::INFINITY);
                paint_vtext(ui, x + (*w - g.size().x) / 2.0, cy, &g);
            }
        }
        x += w + gap;
    }
    total
}

/// A dark, translucent badge fill + a bright label — the high-contrast look shared by the
/// folder-tree count pills and the help keycaps (the mid-gray `quaternary` washes out over a
/// photo). Heavier alpha in light mode: a translucent dark fill over a light panel lands far
/// lighter than its alpha (linear-light compositing).
fn badge_colors(p: &Palette) -> (Color32, Color32) {
    if p.dark {
        (
            Color32::from_rgba_unmultiplied(0, 0, 0, 130),
            Color32::from_gray(228),
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(0, 0, 0, 210),
            Color32::from_gray(250),
        )
    }
}

// ── Inspector panel ──────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn inspector_panel(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    photo: egui::Rect,
    duck: f32,
    insp: &InspectorFrame,
    width: f32,
    fade: f32,
    actions: &mut Vec<PanelAction>,
) {
    let max_h = panel_max_height(photo, 200.0, duck);
    // Content wrap width (pins long EXIF values / Markdown so they wrap instead of widening the
    // Window), tracking the live resizable width less the frame margins and scrollbar gutter.
    let content_w = width - 2.0 * 16.0 - 8.0;
    sdf_panel(
        ctx,
        p,
        alpha,
        "blaze_inspector",
        Align2::RIGHT_TOP,
        in_photo(ctx, photo, Align2::RIGHT_TOP, egui::vec2(-EDGE, EDGE)),
        max_h,
        PANEL_RADIUS,
        egui::Margin::ZERO,
        fade,
        |ui| {
            ui.set_width(width);
            ui.set_max_width(width);
            ui.spacing_mut().item_spacing.y = 0.0;
            // The tab bar is the header (no redundant title); it rides the shared header
            // scaffold so its height/centering/close match the tree + Help.
            let tab = insp.tab;
            // A PDF page's own text and a caption have a Copy of their own, and the header's is the rest.
            let others = matches!(&insp.snapshot, InspectorSnapshot::Text(t)
                if t.page_text.is_some() || t.caption.is_some());
            let (rect, cy, controls_left, copy, close) =
                header_bar(ui, p, Some(copy_label(tab, others)));
            inspector_tabs(ui, p, rect, cy, controls_left, tab, &insp.tabs, actions);
            if close {
                actions.push(PanelAction::CloseInspector);
            }
            if copy {
                actions.push(copy_action(tab));
            }
            groove(ui, p);
            // The transcript has its own scroll area, which follows what's heard, and a footer.
            if let Some(view) = insp
                .transcript
                .as_ref()
                .filter(|_| tab == InspectorTab::Transcript)
            {
                transcript::body(ui, p, view, width, max_h - HEADER_H - 1.0, actions);
                let (w, zone) = resize_handle(
                    ui,
                    p,
                    width,
                    ResizeEdge::Left,
                    INSPECTOR_WIDTH_MIN,
                    INSPECTOR_WIDTH_MAX,
                );
                if let Some(w) = w {
                    actions.push(PanelAction::SetInspectorWidth(w));
                }
                actions.push(PanelAction::InspectorResizeZone(zone));
                return;
            }
            // Key the remembered content height by tab, so switching tabs re-measures.
            let id = match tab {
                InspectorTab::Details => "insp_details",
                InspectorTab::Text => "insp_text",
                InspectorTab::Describe => "insp_describe",
                InspectorTab::Transcript => "insp_transcript",
            };
            scroll_body(ui, id, max_h - HEADER_H, |ui| {
                egui::Frame::none()
                    .inner_margin(egui::Margin::symmetric(16.0, 14.0))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;
                        if let Some(guide) = insp.guide.filter(|g| {
                            tab == InspectorTab::Details
                                || (tab == InspectorTab::Text && *g == documentation::Guide::Pdf)
                        }) {
                            let (label, url) = guide.link();
                            ui.hyperlink_to(label, url);
                        } else if matches!(tab, InspectorTab::Text | InspectorTab::Describe) {
                            ui.hyperlink_to("Text and Describe guide ↗", documentation::TEXT);
                        }
                        match &insp.snapshot {
                            InspectorSnapshot::Details(d) => {
                                details_body(ui, p, d, content_w, actions)
                            }
                            InspectorSnapshot::Text(t) => text_body(ui, p, t, content_w, actions),
                            InspectorSnapshot::Describe(d) => {
                                describe_body(ui, p, d, content_w, actions)
                            }
                            // Drawn when this app has an engine (task #305, slice 2). Until then
                            // `AppCore::inspector_tabs` never offers it.
                            InspectorSnapshot::Transcript(_) => {}
                        }
                    });
            });
            // Resize handle on the left edge (right-anchored panel: drag left → wider).
            let (w, zone) = resize_handle(
                ui,
                p,
                width,
                ResizeEdge::Left,
                INSPECTOR_WIDTH_MIN,
                INSPECTOR_WIDTH_MAX,
            );
            if let Some(w) = w {
                actions.push(PanelAction::SetInspectorWidth(w));
            }
            actions.push(PanelAction::InspectorResizeZone(zone));
        },
    );
}

// ── Export mode's panel (task #89, rung 2) ───────────────────────────────────

/// The Export panel's fixed width (SwiftUI `ExportPanelView.width` is 300; egui's combos and
/// stepped slider want a little more room).
const EXPORT_WIDTH: f32 = 320.0;
const EXPORT_FOOTER_H: f32 = 56.0;
/// Its label column (SwiftUI `labelWidth`).
const EXPORT_LABEL_W: f32 = 96.0;

/// The popup height that shows all `rows` (and `separators`) of an export combo at once.
/// egui's default cap (`combo_height`, 200 pt) hid TIFF at the foot of the Format list and
/// Custom… at the foot of the Size list behind a scroll bar you could barely see (Windows,
/// 2026-11-26). A popup row is a `CONTROL_H` selectable plus the item gap; a separator is its
/// own 6 pt plus the gap. ComboBox shrinks the popup to its content, so a little slack is free.
fn export_list_height(rows: usize, separators: usize) -> f32 {
    let gap = blaze_ui::SPACE_2;
    rows as f32 * (blaze_ui::CONTROL_H + gap) + separators as f32 * (6.0 + gap) + blaze_ui::SPACE_4
}

/// Export mode's panel: format, quality (Lossless for WebP / JPEG XL, compression for PNG),
/// size and Strip metadata, then
/// **Export…** — the egui skin of `ExportPanelView.swift`, drawn from the same core model.
/// blaze-ui controls throughout (themed combos, the stepped slider, the toggle switch, the
/// primary button); every edit becomes a [`PanelAction`] the shell applies to the core.
fn export_panel(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    photo: egui::Rect,
    duck: f32,
    ex: &ExportPanel,
    actions: &mut Vec<PanelAction>,
) {
    let max_h = panel_max_height(photo, 200.0, duck);
    sdf_panel(
        ctx,
        p,
        alpha,
        "blaze_export",
        Align2::RIGHT_TOP,
        in_photo(ctx, photo, Align2::RIGHT_TOP, egui::vec2(-EDGE, EDGE)),
        max_h,
        PANEL_RADIUS,
        egui::Margin::ZERO,
        1.0,
        |ui| {
            ui.set_width(EXPORT_WIDTH);
            ui.set_max_width(EXPORT_WIDTH);
            ui.spacing_mut().item_spacing.y = 0.0;
            let (_, close) = panel_header(ui, p, "Export", None);
            if close {
                actions.push(PanelAction::ExportClose);
            }
            groove(ui, p);
            // Leave room for the fixed action row and both grooves.
            let body_h = max_h - HEADER_H - EXPORT_FOOTER_H - 2.;
            scroll_body(ui, "export", body_h, |ui| {
                egui::Frame::none()
                    .inner_margin(egui::Margin::symmetric(16.0, 14.0))
                    .show(ui, |ui| {
                        blaze_ui::apply_to_ui(ui, p.dark);
                        ui.spacing_mut().item_spacing.y = 10.0;
                        export_body(ui, p, ex, actions);
                    });
            });
            groove(ui, p);
            export_footer(ui, p, ex, actions);
        },
    );
}

fn export_body(ui: &mut egui::Ui, p: &Palette, ex: &ExportPanel, actions: &mut Vec<PanelAction>) {
    let s = ex.settings;
    // What's being exported: the name, then the frame (a video / animation), its size, and
    // the original file's size once the preview has read it ("2880 × 2600 · 300 KB").
    match &ex.source {
        Some(src) => {
            ui.label(
                RichText::new(&src.name)
                    .family(FontFamily::Name(blaze_ui::SEMIBOLD.into()))
                    .color(p.text),
            );
            let detail: Vec<String> = src
                .frame
                .iter()
                .cloned()
                .chain(src.dims.map(dims_label))
                .chain(Some(ex.preview.source_size_text()).filter(|t| !t.is_empty()))
                .collect();
            if !detail.is_empty() {
                ui.label(RichText::new(detail.join(" · ")).color(panel_secondary(p)));
            }
            if let Some(why) = &src.blocked {
                ui.label(RichText::new(why).color(panel_secondary(p)));
            }
        }
        None => {
            ui.label(RichText::new("Nothing to export").color(panel_secondary(p)));
        }
    }
    let enabled = ex.source.as_ref().is_some_and(|s| s.blocked.is_none());
    ui.add_enabled_ui(enabled, |ui| {
        export_row(ui, p, "Format", |ui| {
            let mut f = s.format;
            // What this build writes, grouped as on the Mac: the everyday two, the modern
            // ones, then TIFF.
            let group = |c: FormatChoice| match c {
                FormatChoice::Png | FormatChoice::Jpeg => 0,
                FormatChoice::Tiff => 2,
                _ => 1,
            };
            let separators = ex
                .formats
                .windows(2)
                .filter(|w| group(w[0]) != group(w[1]))
                .count();
            egui::ComboBox::from_id_salt("export_format")
                .selected_text(f.label())
                .width(120.0)
                .height(export_list_height(ex.formats.len(), separators))
                .show_ui(ui, |ui| {
                    blaze_ui::apply_to_ui(ui, p.dark);
                    for (i, &c) in ex.formats.iter().enumerate() {
                        if i > 0 && group(c) != group(ex.formats[i - 1]) {
                            ui.separator();
                        }
                        ui.selectable_value(&mut f, c, c.label());
                    }
                });
            if f != s.format {
                actions.push(PanelAction::ExportFormat(f));
            }
        });
        if let Some(lossless) = s.lossless() {
            ui.horizontal(|ui| {
                ui.add_space(EXPORT_LABEL_W + ui.spacing().item_spacing.x);
                let mut on = lossless;
                let r = blaze_ui::toggle(ui, p, &mut on)
                    .on_hover_text("Keep every pixel exactly, in a bigger file");
                ui.label(RichText::new("Lossless").color(p.text));
                if r.changed() {
                    actions.push(PanelAction::ExportLossless(on));
                }
            });
        }
        if let Some(stored) = s.stored_quality() {
            // Lossless greys the slider out rather than removing it: the rows below stay put,
            // and the value is still there when Lossless goes off.
            export_row(ui, p, "Quality", |ui| {
                ui.add_enabled_ui(s.quality().is_some(), |ui| {
                    // The blaze-ui theme's slider is 200 pt long (the Settings window's); here it
                    // shares the ~184 pt controls column with its value box. At 200 pt the row
                    // overflowed, the panel grew ~100 pt to the left on every lossy format, and
                    // its background stayed 320 pt wide, so the photo showed through the labels
                    // (Windows, 2026-11-26). Fit the track to what the row has left.
                    let value_w = blaze_ui::SLIDER_VALUE_W + ui.spacing().item_spacing.x;
                    ui.spacing_mut().slider_width = (ui.available_width() - value_w).max(48.0);
                    let mut q = stored;
                    blaze_ui::slider_stepped(
                        ui,
                        &mut q,
                        blaze_app_core::export_panel::QUALITY_MIN
                            ..=blaze_app_core::export_panel::QUALITY_MAX,
                        blaze_app_core::export_panel::QUALITY_STEP as f64,
                        0,
                        "",
                    )
                    .on_hover_text("Higher keeps more detail in a bigger file. [ and ] step it.");
                    if q != stored {
                        actions.push(PanelAction::ExportQuality(q));
                    }
                });
            });
        }
        if s.format == FormatChoice::Png {
            export_row(ui, p, "Compression", |ui| {
                let mut c = s.png;
                egui::ComboBox::from_id_salt("export_png")
                    .selected_text(c.label())
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        blaze_ui::apply_to_ui(ui, p.dark);
                        for o in PngCompression::ALL {
                            ui.selectable_value(&mut c, o, o.label());
                        }
                    })
                    .response
                    .on_hover_text(
                        "PNG is lossless at every level; this trades file size against time",
                    );
                if c != s.png {
                    actions.push(PanelAction::ExportPngCompression(c));
                }
            });
        }
        export_row(ui, p, "Size", |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let current = ex
                    .sizes
                    .iter()
                    .find(|o| o.choice == s.size)
                    .map_or_else(|| "Full size".to_string(), |o| o.label.clone());
                let mut picked = None;
                let mut custom = false;
                egui::ComboBox::from_id_salt("export_size")
                    .selected_text(current)
                    .width(120.0)
                    // Every preset, then a separator and Custom….
                    .height(export_list_height(ex.sizes.len() + 1, 1))
                    .show_ui(ui, |ui| {
                        blaze_ui::apply_to_ui(ui, p.dark);
                        for o in &ex.sizes {
                            // Presets at or above the image's own size are greyed: never upscaled.
                            let r = ui.add_enabled(
                                o.enabled,
                                egui::SelectableLabel::new(o.choice == s.size, &o.label),
                            );
                            if r.clicked() {
                                picked = Some(o.choice);
                            }
                        }
                        ui.separator();
                        if ui
                            .add(egui::SelectableLabel::new(false, "Custom\u{2026}"))
                            .clicked()
                        {
                            custom = true;
                        }
                    });
                if let Some(c) = picked.filter(|c| *c != s.size) {
                    actions.push(PanelAction::ExportSize(c));
                }
                if custom {
                    actions.push(PanelAction::ExportCustomSize);
                }
                if let Some(d) = ex.output_dims {
                    ui.label(RichText::new(dims_label(d)).color(panel_secondary(p)));
                }
            });
        });
        ui.horizontal(|ui| {
            let mut strip = s.strip_metadata;
            let r = blaze_ui::toggle(ui, p, &mut strip).on_hover_text(
                "Leave out camera details, dates and location. The color profile is kept.",
            );
            ui.label(RichText::new("Strip metadata").color(p.text));
            ui.hyperlink_to("Help ↗", documentation::EXPORT_METADATA);
            if r.changed() {
                actions.push(PanelAction::ExportStripMetadata(strip));
            }
        });
        // Unchecking reveals what to keep (plan § 3.7); a category the photo lacks is greyed.
        if !s.strip_metadata {
            use blaze_app_core::export_panel::MetadataKind;
            for kind in MetadataKind::ALL {
                let available = ex.preview.available.is_none_or(|a| a.get(kind));
                ui.add_enabled_ui(available, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(24.0);
                        let mut on = s.keep.get(kind);
                        let r = blaze_ui::toggle(ui, p, &mut on);
                        ui.label(RichText::new(kind.label()).color(p.text));
                        if r.changed() {
                            actions.push(PanelAction::ExportKeep(kind, on));
                        }
                    });
                });
            }
        }
        export_row(ui, p, "Preview", |ui| {
            ui.add_enabled_ui(ex.preview.can_flick(), |ui| {
                let mut side = ex.preview.side;
                egui::ComboBox::from_id_salt("export_preview_side")
                    .selected_text(side.label())
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        blaze_ui::apply_to_ui(ui, p.dark);
                        for o in [Side::Export, Side::Original] {
                            ui.selectable_value(&mut side, o, o.label());
                        }
                    })
                    .response
                    .on_hover_text(
                        "Y switches between the export and the original; hold Y to peek",
                    );
                if side != ex.preview.side {
                    actions.push(PanelAction::ExportPreviewSide(side));
                }
            });
        });
        // F20: lay a resized export out at its own size. Always present (greyed at full size)
        // so choosing a size never moves the rows, as on the Mac.
        ui.add_enabled_ui(ex.preview.resized, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(EXPORT_LABEL_W + ui.spacing().item_spacing.x);
                let mut on = ex.preview.own_size;
                let r = blaze_ui::toggle(ui, p, &mut on).on_hover_text(
                    "Lay the preview out at the export's own size; View > Original 1:1 then shows its pixels",
                );
                ui.label(RichText::new("Show at export size").color(p.text));
                if r.changed() {
                    actions.push(PanelAction::ExportPreviewOwnSize(on));
                }
            });
        });
    });
    for note in &ex.notes {
        ui.label(RichText::new(note).size(12.0).color(panel_secondary(p)));
    }
}

/// Keep the live estimate and the action together while options scroll.
/// Allocate exactly one row so enabling more metadata never pushes it down.
fn export_footer(ui: &mut egui::Ui, p: &Palette, ex: &ExportPanel, actions: &mut Vec<PanelAction>) {
    ui.allocate_ui_with_layout(
        egui::vec2(EXPORT_WIDTH, EXPORT_FOOTER_H),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            blaze_ui::apply_to_ui(ui, p.dark);
            ui.spacing_mut().item_spacing.x = 0.;
            ui.add_space(16.);
            let r = ui
                .add_enabled_ui(ex.can_export, |ui| {
                    blaze_ui::primary_button(ui, p, "Export…")
                })
                .inner
                .on_hover_text("Export with these settings (Ctrl+Enter)");
            if r.clicked() {
                actions.push(PanelAction::ExportCommit);
            }
            ui.add_space(10.);
            let text_w = ui.available_width() - 16.;
            let size = ex.preview.size_text();
            ui.allocate_ui_with_layout(
                egui::vec2(text_w, blaze_ui::CONTROL_H),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 1.;
                    ui.spacing_mut().interact_size.y = 0.;
                    ui.label(
                        RichText::new("File size")
                            .size(12.)
                            .color(panel_secondary(p)),
                    );
                    ui.add(
                        egui::Label::new(RichText::new(&size).size(13.5).color(p.text)).truncate(),
                    )
                    .on_hover_text(size);
                },
            );
        },
    );
}

/// A labelled row: the label in a fixed leading column, the control beside it.
fn export_row(ui: &mut egui::Ui, p: &Palette, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(EXPORT_LABEL_W, blaze_ui::CONTROL_H),
            egui::Sense::hover(),
        );
        let g = galley(
            ui,
            label,
            FontId::proportional(13.5),
            panel_secondary(p),
            EXPORT_LABEL_W,
        );
        paint_vtext(ui, rect.left(), rect.center().y, &g);
        add(ui);
    });
}

/// The segmented tab control (Details / Text / Describe), drawn manually into the header so
/// the selected pill, the icons, and the label text all share one vertical center — a
/// rounded track, the selected segment filled accent with white text. Sized to its labels
/// and placed at `header_rect.left()+pad`, vertically centered on `cy`.
#[allow(clippy::too_many_arguments)]
fn inspector_tabs(
    ui: &mut egui::Ui,
    p: &Palette,
    header_rect: egui::Rect,
    cy: f32,
    controls_left: f32,
    current: InspectorTab,
    offered: &[InspectorTab],
    actions: &mut Vec<PanelAction>,
) {
    // Icons roughly match the SwiftUI SF Symbols (info.circle / text.viewfinder / sparkles).
    // Only the file's own: a recording has Details and Transcript (task #293).
    let tabs: Vec<(InspectorTab, &str, Icon)> = [
        (InspectorTab::Details, "Details", Icon::Info),
        (InspectorTab::Text, "Text", Icon::Text),
        (InspectorTab::Describe, "Describe", Icon::Sparkles),
        (InspectorTab::Transcript, "Transcript", Icon::Captions),
    ]
    .into_iter()
    .filter(|(tab, ..)| offered.contains(tab))
    .collect();
    let font = FontId::new(12.5, FontFamily::Proportional);
    let icon_sz = 12.5;
    let icon_gap = 5.0;
    let track_h = 24.0;
    let track_left = header_rect.left() + HEADER_PAD_H;
    // Room before the right-hand copy/close icons — the tab bar never runs under them.
    let avail = (controls_left - 8.0 - track_left).max(40.0);
    // Measure each label once (reused for the fit decision and the natural widths).
    let label_ws: Vec<f32> = tabs
        .iter()
        .map(|(_, l, _)| {
            galley(ui, l, font.clone(), Color32::PLACEHOLDER, f32::INFINITY)
                .size()
                .x
        })
        .collect();
    // Fit-driven shedding (three tabs — tighter than the left pane's two, so decide by what
    // actually fits rather than a fixed width threshold, which also adapts to the copy button):
    // icon + label when it fits, else label-only (icons dropped) as the Inspector narrows, else
    // icon-only near the floor. Same three modes + drawing as `left_pane_tabs`.
    let mode_total = |show_icon: bool, show_label: bool| -> f32 {
        let seg_pad = if show_label { 10.0 } else { 8.0 };
        label_ws
            .iter()
            .map(|lw| {
                let icon_part = if show_icon { icon_sz } else { 0.0 };
                let label_part = if show_label {
                    let gap = if show_icon { icon_gap } else { 0.0 };
                    gap + lw
                } else {
                    0.0
                };
                icon_part + label_part + seg_pad * 2.0
            })
            .sum::<f32>()
            + 4.0
    };
    let (show_icon, show_label) = if mode_total(true, true) <= avail {
        (true, true)
    } else if mode_total(false, true) <= avail {
        (false, true)
    } else {
        (true, false)
    };
    let seg_pad = if show_label { 10.0 } else { 8.0 };
    // Natural segment widths for the chosen content, then scaled down so the track never
    // overflows even at the floor (the left-pane lesson — clamping alone let segments spill).
    let natural: Vec<f32> = label_ws
        .iter()
        .map(|lw| {
            let icon_part = if show_icon { icon_sz } else { 0.0 };
            let label_part = if show_label {
                let gap = if show_icon { icon_gap } else { 0.0 };
                gap + lw
            } else {
                0.0
            };
            icon_part + label_part + seg_pad * 2.0
        })
        .collect();
    let natural_total = natural.iter().sum::<f32>() + 4.0;
    let scale = (avail / natural_total).min(1.0);
    let widths: Vec<f32> = natural.iter().map(|w| w * scale).collect();
    let total = natural_total * scale;
    let track = egui::Rect::from_min_size(
        egui::pos2(track_left, cy - track_h / 2.0),
        egui::vec2(total, track_h),
    );
    crate::sdf_rect::round_rect(ui, track, 7.0, quaternary(p), 0.0, Color32::TRANSPARENT);
    let mut x = track_left + 2.0 * scale;
    for ((tab, label, icon), w) in tabs.iter().zip(&widths) {
        let seg = egui::Rect::from_min_size(
            egui::pos2(x, track.top() + 2.0),
            egui::vec2(*w, track_h - 4.0),
        );
        let resp = ui.interact(seg, ui.id().with(("tab", *label)), egui::Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let selected = *tab == current;
        named_tab(ui, &resp, label, selected);
        if selected {
            crate::sdf_rect::round_rect(ui, seg, 5.0, p.accent, 0.0, Color32::TRANSPARENT);
        }
        let color = if selected {
            p.on_accent
        } else {
            panel_secondary(p)
        };
        match (show_icon, show_label) {
            // Icon + label: center the [icon · gap · label] group in the segment.
            (true, true) => {
                let g = galley(ui, label, font.clone(), color, f32::INFINITY);
                let group_w = icon_sz + icon_gap + g.size().x;
                let gx = seg.center().x - group_w / 2.0;
                blaze_ui::icon::paint_with_label(ui, gx, cy, *icon, icon_sz, color, icon_gap, &g);
            }
            // Label only (icons dropped as the Inspector narrows).
            (false, true) => {
                let g = galley(ui, label, font.clone(), color, f32::INFINITY);
                paint_vtext(ui, seg.center().x - g.size().x / 2.0, cy, &g);
            }
            // Icon only (labels dropped near the floor).
            _ => {
                blaze_ui::icon::paint_tinted(ui, sq(seg.center().x, cy, icon_sz), *icon, color);
            }
        }
        if resp.clicked() && !selected {
            actions.push(PanelAction::SelectTab(*tab));
        }
        x += w;
    }
}

/// The header Copy's tooltip, as on the Mac.
fn copy_label(tab: InspectorTab, others: bool) -> &'static str {
    match tab {
        InspectorTab::Details => "Copy details",
        InspectorTab::Text if others => "Copy recognized text and QR codes",
        InspectorTab::Text => "Copy all text",
        InspectorTab::Describe => "Copy description",
        InspectorTab::Transcript => "Copy transcript",
    }
}

fn copy_action(tab: InspectorTab) -> PanelAction {
    match tab {
        InspectorTab::Details => PanelAction::CopyDetails,
        InspectorTab::Text => PanelAction::CopyText,
        InspectorTab::Describe => PanelAction::CopyDescribe,
        InspectorTab::Transcript => PanelAction::CopyTranscript,
    }
}

fn details_body(
    ui: &mut egui::Ui,
    p: &Palette,
    d: &DetailsPanel,
    content_w: f32,
    actions: &mut Vec<PanelAction>,
) {
    if d.rows.is_empty() {
        ui.label(RichText::new("Nothing to show").color(panel_secondary(p)));
        return;
    }
    // Pin the content width so long EXIF values (e.g. the Flash string) **wrap** inside the
    // panel instead of widening the whole Window — egui grows an auto-sized Window to fit a
    // non-wrapping row, which is what blew the panel out to full width. Everything below
    // wraps at this width. (Leaves room for the vertical scrollbar the tab usually shows.)
    ui.set_width(content_w);
    for row in &d.rows {
        match row {
            DetailRow::Span { text, bold } => {
                let font = if *bold {
                    FontId::new(
                        DETAIL_HEADER_SIZE,
                        FontFamily::Name(blaze_ui::SEMIBOLD.into()),
                    )
                } else {
                    FontId::new(DETAIL_SIZE, FontFamily::Proportional)
                };
                ui.add(
                    egui::Label::new(RichText::new(text).font(font).color(p.text))
                        .wrap()
                        .selectable(true),
                );
            }
            DetailRow::Pair { label, value } => {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    // Fixed leading label column; a long label (ComponentsConfiguration…)
                    // wraps within it rather than shoving the value column right.
                    ui.allocate_ui(egui::vec2(PAIR_LABEL_W, 0.0), |ui| {
                        ui.set_width(PAIR_LABEL_W);
                        ui.add(
                            egui::Label::new(
                                RichText::new(label)
                                    .size(DETAIL_SIZE)
                                    .color(panel_secondary(p)),
                            )
                            .wrap(),
                        );
                    });
                    // Value fills the remaining width and wraps.
                    ui.add(
                        egui::Label::new(RichText::new(value).size(DETAIL_SIZE).color(p.text))
                            .wrap()
                            .selectable(true),
                    );
                });
            }
            // A chapter (task #341): its time is a link that takes one there.
            DetailRow::Chapter { row, time, title } => {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.allocate_ui(egui::vec2(PAIR_LABEL_W, 0.0), |ui| {
                        ui.set_width(PAIR_LABEL_W);
                        let time = RichText::new(time).size(DETAIL_SIZE).color(p.accent);
                        let link = ui.add(egui::Link::new(time));
                        if link.on_hover_text(format!("Go to {title}")).clicked() {
                            actions.push(PanelAction::ListedChapter(*row));
                        }
                    });
                    ui.add(
                        egui::Label::new(RichText::new(title).size(DETAIL_SIZE).color(p.text))
                            .wrap()
                            .selectable(true),
                    );
                });
            }
            // A label + italic muted note (task #137): why a value is missing,
            // styled so it cannot be mistaken for the value itself.
            DetailRow::Note { label, text } => {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.allocate_ui(egui::vec2(PAIR_LABEL_W, 0.0), |ui| {
                        ui.set_width(PAIR_LABEL_W);
                        ui.add(
                            egui::Label::new(
                                RichText::new(label)
                                    .size(DETAIL_SIZE)
                                    .color(panel_secondary(p)),
                            )
                            .wrap(),
                        );
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(text)
                                .size(DETAIL_SIZE)
                                .color(panel_secondary(p))
                                .italics(),
                        )
                        .wrap()
                        .selectable(true),
                    );
                });
            }
            // A section heading with inline buttons (task #137): the heading text
            // on the left, its actions right-aligned on the same line, so the
            // copy controls sit with the data they copy.
            DetailRow::Section {
                text,
                actions: acts,
            } => {
                let font = FontId::new(
                    DETAIL_HEADER_SIZE,
                    FontFamily::Name(blaze_ui::SEMIBOLD.into()),
                );
                let row_h = ui.text_style_height(&egui::TextStyle::Body).max(18.0);
                let g = galley(ui, text, font, p.text, f32::INFINITY);
                let btn_font = FontId::new(DETAIL_SIZE, FontFamily::Proportional);
                let buttons: Vec<_> = acts
                    .iter()
                    .map(|a| galley(ui, &a.label, btn_font.clone(), p.accent, f32::INFINITY))
                    .collect();
                // A narrow panel puts the buttons on a line of their own, under the heading,
                // rather than over its end (task #348: "Generation (Automatic1111)").
                let gap = 12.0;
                let buttons_w = buttons.iter().map(|b| b.size().x + gap).sum::<f32>();
                let width = ui.available_width();
                let one_line = buttons.is_empty() || g.size().x + 4.0 + buttons_w <= width;
                let lines = if one_line { 1.0 } else { 2.0 };
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(width, row_h * lines), egui::Sense::hover());
                let cy = rect.top() + row_h / 2.0;
                paint_vtext(ui, rect.left(), cy, &g);
                // The buttons' line: the heading's, or the one under it.
                let (top, cy) = if one_line {
                    (rect.top(), cy)
                } else {
                    (rect.top() + row_h, cy + row_h)
                };
                // Right-to-left so the rightmost button keeps its edge as labels
                // change width (the prompt button is present only sometimes).
                let mut right = rect.right();
                for (i, (a, bg)) in acts.iter().zip(buttons).enumerate().rev() {
                    let bw = bg.size().x;
                    let x = right - bw;
                    paint_vtext(ui, x, cy, &bg);
                    let hit = egui::Rect::from_min_max(
                        egui::pos2(x - 4.0, top),
                        egui::pos2(right + 2.0, top + row_h),
                    );
                    let resp = ui.interact(
                        hit,
                        ui.id().with(("section_btn", i, text)),
                        egui::Sense::click(),
                    );
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        actions.push(PanelAction::DispatchAction(a.action));
                    }
                    right = x - gap;
                }
            }
            // A wrapped paragraph (a generation prompt, task #137): full width,
            // no label column — the heading above it names it. Selectable so a
            // prompt can be dragged out without the Copy command.
            DetailRow::Body { text } => {
                ui.add(
                    egui::Label::new(RichText::new(text).size(DETAIL_SIZE).color(p.text))
                        .wrap()
                        .selectable(true),
                );
            }
        }
    }
}

/// Tint the selected PDF text (task #182): the core's rectangles, in physical pixels, on the
/// overlay's bottom layer, so every panel draws over them. The Mac's accent at 32%.
pub fn pdf_text_highlights(ctx: &egui::Context, dark: bool, rects: &[[f32; 4]]) {
    if rects.is_empty() {
        return;
    }
    let ppp = ctx.pixels_per_point();
    let a = Palette::new(dark).accent;
    let fill = egui::Color32::from_rgba_unmultiplied(a.r(), a.g(), a.b(), 82);
    let painter = ctx.layer_painter(egui::LayerId::background());
    for r in rects {
        let rect = egui::Rect::from_min_max(
            egui::pos2(r[0] / ppp, r[1] / ppp),
            egui::pos2(r[2] / ppp, r[3] / ppp),
        );
        painter.rect_filled(rect, 0.0, fill);
    }
}

/// The Text tab's PDF section (task #182, the Mac's layout): the page's own text, folded, with
/// Copy on its heading, then how to select it. Image text follows under its own heading.
fn pdf_text_section(
    ui: &mut egui::Ui,
    p: &Palette,
    t: &TextPanel,
    content_w: f32,
    actions: &mut Vec<PanelAction>,
) {
    if t.page_text.is_none() && t.page_text_note.is_none() {
        return;
    }
    let heading = FontId::new(14.0, FontFamily::Name(blaze_ui::SEMIBOLD.into()));
    match (&t.page_text, t.page_text_note) {
        (Some(text), _) => {
            let id = ui.make_persistent_id("pdf_text_section");
            let state = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                false,
            );
            let header = state.show_header(ui, |ui| {
                ui.label(
                    RichText::new("PDF text")
                        .font(heading.clone())
                        .color(p.text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let copy = ui
                        .add(
                            egui::Label::new(RichText::new("Copy").color(p.accent))
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Copy PDF page text");
                    if copy.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if copy.clicked() {
                        actions.push(PanelAction::CopyPageText);
                    }
                });
            });
            header.body(|ui| {
                ui.set_max_width(content_w);
                // Not selectable: Ctrl+C never reaches a selection in the overlay, and this
                // section's own Copy takes it all.
                ui.add(
                    egui::Label::new(RichText::new(text.as_ref()).color(p.text))
                        .wrap()
                        .selectable(false),
                );
            });
        }
        // Nothing to fold away: say why under the heading.
        (None, Some(note)) => {
            ui.label(
                RichText::new("PDF text")
                    .font(heading.clone())
                    .color(p.text),
            );
            ui.label(RichText::new(note).color(panel_secondary(p)));
        }
        (None, None) => {}
    }
    if t.page_text.is_some() {
        ui.label(
            RichText::new("Drag over text on the page to select it. Alt-drag to pan.")
                .size(12.0)
                .color(panel_secondary(p)),
        );
    }
    ui.add_space(4.0);
    ui.label(
        RichText::new("Image text and QR codes")
            .font(heading)
            .color(p.text),
    );
}

fn text_body(
    ui: &mut egui::Ui,
    p: &Palette,
    t: &TextPanel,
    content_w: f32,
    actions: &mut Vec<PanelAction>,
) {
    if let Some(beside) = &t.caption {
        ui.set_max_width(content_w);
        let of_a_pdf = t.page_text.is_some() || t.page_text_note.is_some();
        caption::section(ui, p, beside, of_a_pdf, actions);
    }
    pdf_text_section(ui, p, t, content_w, actions);
    match &t.body {
        TextBody::NoPhoto => {}
        TextBody::Scanning => {
            ui.label(RichText::new("Reading text…").color(panel_secondary(p)));
        }
        TextBody::Idle(offer) => offer_button(ui, p, Icon::Text, offer, actions),
        TextBody::Ready {
            qr,
            paragraphs,
            ocr_error,
        } => {
            for q in qr {
                with_links(ui, p, &format!("QR code → {q}"), true);
            }
            for para in paragraphs {
                with_links(ui, p, para, true);
            }
            if paragraphs.is_empty() {
                if let Some(e) = ocr_error {
                    ui.label(RichText::new(e).color(panel_secondary(p)));
                } else if qr.is_empty() {
                    ui.label(RichText::new("No text found").color(panel_secondary(p)));
                }
            }
        }
    }
}

/// What a tool can do for this picture or text, with its key: "Describe", and a D.
fn offer_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: Icon,
    offer: &blaze_app_core::panels::Offer,
    actions: &mut Vec<PanelAction>,
) {
    let width = open_button_width(ui, offer.label, &offer.key);
    if open_button(ui, p, icon, offer.label, &offer.key, width) {
        actions.push(PanelAction::DispatchAction(offer.action));
    }
}

/// Words with their web addresses as links.
fn with_links(ui: &mut egui::Ui, p: &Palette, text: &str, selectable: bool) {
    let words = |ui: &mut egui::Ui, words: &str| {
        if !words.is_empty() {
            let words = egui::Label::new(RichText::new(words).color(p.text)).wrap();
            ui.add(words.selectable(selectable));
        }
    };
    let links = blaze_app_core::web_links::links(text);
    if links.is_empty() {
        return words(ui, text);
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let mut done = 0;
        for (at, to) in links {
            words(ui, &text[done..at.start]);
            ui.hyperlink_to(&text[at.clone()], to);
            done = at.end;
        }
        words(ui, &text[done..]);
    });
}

fn describe_body(
    ui: &mut egui::Ui,
    p: &Palette,
    d: &DescribePanel,
    content_w: f32,
    actions: &mut Vec<PanelAction>,
) {
    // Empty deck → nothing (no header over a photo-less state).
    if matches!(d.body, DescribeBody::NoPhoto) {
        return;
    }
    // A stable "Description" heading carrying the **Ask** button (matches the SwiftUI kind-0
    // header): always present so the Ask affordance doesn't jump as the body state changes.
    describe_header(ui, p, d, actions);
    match &d.body {
        DescribeBody::NoPhoto => {}
        DescribeBody::Idle(offer) => offer_button(ui, p, Icon::Sparkles, offer, actions),
        DescribeBody::Busy(what) => {
            ui.label(RichText::new(*what).color(panel_secondary(p)));
        }
        DescribeBody::Ready(text) => {
            // Render the AI text as block-level Markdown (headings / lists / emphasis), like
            // the SwiftUI Describe tab. Wrap at the pinned content width so nothing widens the
            // panel (the Details-tab lesson).
            crate::md::render(ui, p, text, content_w);
        }
        DescribeBody::Error(text) | DescribeBody::Waiting(text, _) => {
            ui.add(
                egui::Label::new(RichText::new(text).color(panel_secondary(p)))
                    .wrap()
                    .selectable(true),
            );
        }
    }
}

/// The Describe tab's "Description" heading + right-aligned **Ask** button (a
/// message-question icon + "Ask" in the accent). Clicking opens the ask-a-question dialog
/// (`Action::AskImage`). Mirrors the SwiftUI header's Ask affordance. Laid out **by hand**
/// (like the panel headers) so the 14pt heading, the 13pt "Ask", and the icon all sit on one
/// centerline — egui's `horizontal` won't center mixed sizes + an icon.
fn describe_header(
    ui: &mut egui::Ui,
    p: &Palette,
    d: &DescribePanel,
    actions: &mut Vec<PanelAction>,
) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), egui::Sense::hover());
    let cy = rect.center().y;
    let title = galley(
        ui,
        d.title,
        FontId::new(14.0, FontFamily::Name(blaze_ui::SEMIBOLD.into())),
        p.text,
        f32::INFINITY,
    );
    paint_vtext(ui, rect.left(), cy, &title);
    if !d.asks {
        return;
    }
    // Ask affordance on the right: [icon · "Ask"], both accent, one click target.
    let ask = galley(
        ui,
        "Ask",
        FontId::new(13.0, FontFamily::Proportional),
        p.accent,
        f32::INFINITY,
    );
    let icon_sz = 13.0;
    let gap = 5.0;
    let group_w = icon_sz + gap + ask.size().x;
    let gx = rect.right() - group_w;
    let tint = blaze_ui::icon::tone_color(Tone::Accent, p);
    blaze_ui::icon::paint_with_label(ui, gx, cy, Icon::MessageQuestion, icon_sz, tint, gap, &ask);
    let hit = egui::Rect::from_min_max(egui::pos2(gx - 3.0, rect.top()), rect.right_bottom());
    let resp = ui.interact(hit, ui.id().with("ask_btn"), egui::Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        actions.push(PanelAction::Ask);
    }
}

// ── Folder-tree panel ────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn tree_panel(
    ctx: &egui::Context,
    p: &Palette,
    alpha: u8,
    photo: egui::Rect,
    duck: f32,
    tree: &TreeFrame,
    pane_width: f32,
    fade: f32,
    actions: &mut Vec<PanelAction>,
) {
    let max_h = panel_max_height(photo, 200.0, duck);
    sdf_panel(
        ctx,
        p,
        alpha,
        "blaze_tree",
        Align2::LEFT_TOP,
        in_photo(ctx, photo, Align2::LEFT_TOP, egui::vec2(EDGE, EDGE)),
        max_h,
        PANEL_RADIUS,
        egui::Margin::ZERO,
        fade,
        |ui| {
            ui.set_width(pane_width);
            ui.set_max_width(pane_width);
            // No inter-element gap: header, groove, and body stack flush, so the panel is
            // exactly its content height and honors the bottom edge inset (#1). Each region
            // owns its own internal padding.
            ui.spacing_mut().item_spacing.y = 0.0;
            // With a thumbnail strip available (task #83) the header is the shared left-pane
            // tab bar (Folders | Thumbnails), Folders selected; otherwise the plain title.
            let close = if tree.tabs {
                let (rect, cy, controls_left, _copy, close) = header_bar(ui, p, None);
                let here = (LeftTab::Folders, tree.book);
                left_pane_tabs(ui, p, rect, cy, controls_left, here, actions);
                close
            } else {
                panel_header(ui, p, "Folders", None).1
            };
            if close {
                actions.push(PanelAction::CloseTree);
            }
            groove(ui, p);
            // The folder list scrolls once it overflows. Use the shared `scroll_body` helper —
            // the SAME definite-height ScrollArea (`max_height` + `min_scrolled_height`, sized
            // from the remembered content height) the Inspector and Help panels use. This is
            // load-bearing: a bare `ScrollArea` inside this auto-sizing Window — or one merely
            // wrapped in `allocate_ui` — never gets a definite height, so it lays the rows out
            // at *full* content height and never enters scroll/clip mode. The rows then render
            // past the panel and bleed over the photo (top into the header, bottom over the
            // image) even though the layout geometry and background are correct — the clip is
            // what's missing, and `max_height` is what turns it on. The panel background (sized
            // to the real content bounds in `sdf_panel`) then encloses exactly this body.
            let body_top = HEADER_H + 1.0; // header + groove
            scroll_body(ui, "blaze_tree", max_h - body_top, |ui| {
                egui::Frame::none()
                    .inner_margin(egui::Margin::symmetric(0.0, 6.0))
                    .show(ui, |ui| {
                        // Dense list: drop blaze_ui's 32px control-height minimum so rows
                        // hug their content instead of each nested layout reserving 32px.
                        ui.spacing_mut().interact_size.y = 0.0;
                        ui.spacing_mut().item_spacing.y = 1.0;
                        if tree.archive.is_empty() {
                            // Disk deck: the Finder-style FsTree (chevron expand/collapse).
                            if let Some(parent) = &tree.parent_name {
                                up_row(ui, p, parent, actions);
                            }
                            rows_in_sight(ui, tree.rows.len(), TREE_ROW_H, |ui, i| {
                                tree_row(ui, p, &tree.rows[i], actions);
                            });
                        } else {
                            // Archive/empty deck: flat, click-to-activate rows (task #66).
                            for row in &tree.archive {
                                archive_tree_row(ui, p, row, actions);
                            }
                        }
                    });
            });
            let (w, zone) = resize_handle(
                ui,
                p,
                pane_width,
                ResizeEdge::Right,
                PANE_WIDTH_MIN,
                PANE_WIDTH_MAX,
            );
            if let Some(w) = w {
                actions.push(PanelAction::SetPaneWidth(w));
            }
            actions.push(PanelAction::PaneResizeZone(zone));
        },
    );
}

/// Map the core's v1 `folder_tree_panel` (an archive/empty deck) into flat [`ArchiveTreeRow`]s
/// — the winit port of the macOS FFI's archive branch (`tree_refresh`). A row is clickable
/// exactly when it carries a target (a `…` marker doesn't); its `index` is what a click hands
/// `AppCore::tree_activate`. Pure, so the mapping is unit-tested without a core or egui.
fn archive_tree_rows(panel: &blaze_app_core::overlay::TreePanel) -> Vec<ArchiveTreeRow> {
    panel
        .rows
        .iter()
        .enumerate()
        .map(|(index, r)| ArchiveTreeRow {
            index,
            depth: r.depth,
            name: r.name.clone(),
            current: r.current,
            up: r.up,
            marker: r.marker,
            clickable: panel.targets.get(index).is_some_and(Option::is_some),
            count: r.count,
        })
        .collect()
}

/// One **archive** tree row — flat, no chevron: a folder re-scopes the deck on click, the
/// root row backs out to the whole archive, the `up` row exits to the containing disk folder,
/// and a `…` marker is inert. Activation resolves by index through `AppCore::tree_activate`,
/// so this mirrors the macOS FFI's flat archive list (task #66). The geometry matches
/// [`tree_row`] minus the chevron column, so names line up whichever deck is open.
fn archive_tree_row(
    ui: &mut egui::Ui,
    p: &Palette,
    row: &ArchiveTreeRow,
    actions: &mut Vec<PanelAction>,
) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), TREE_ROW_H),
        egui::Sense::hover(),
    );
    let cy = rect.center().y;
    let indent = row.depth as f32 * TREE_INDENT + TREE_BASE_INDENT;
    let icon_x = rect.left() + indent;

    if row.marker {
        // A dim, inert "…" collapse marker (an over-deep chain folded its middle levels).
        let g = galley(
            ui,
            &row.name,
            FontId::new(TREE_NAME_SIZE, FontFamily::Proportional),
            panel_secondary(p),
            (rect.right() - 10.0 - icon_x).max(10.0),
        );
        paint_vtext(ui, icon_x, cy, &g);
        return;
    }

    // Lead glyph: an up-arrow for the exit row, else a folder icon (open + accent = current).
    // (A folder is painted once the name has set the line it sits on.)
    let icon_center = sq(icon_x + TREE_ICON_SIZE / 2.0, cy, TREE_ICON_SIZE);
    let folder = if row.up {
        draw_up_arrow(ui.painter(), icon_center, panel_secondary(p));
        None
    } else if row.current {
        Some((Icon::FolderOpen, Tone::Accent))
    } else {
        Some((Icon::Folder, Tone::Neutral))
    };

    // Count pill on the right; the name truncates into what's left.
    let mut name_right = rect.right() - 10.0;
    if let Some(count) = row.count {
        name_right -= tree_pill(ui, p, count, name_right, cy) + 6.0;
    }
    let name_x = icon_x + TREE_ICON_SIZE + 6.0;
    let font = if row.current {
        FontId::new(TREE_NAME_SIZE, FontFamily::Name(blaze_ui::SEMIBOLD.into()))
    } else {
        FontId::new(TREE_NAME_SIZE, FontFamily::Proportional)
    };
    let g = galley(ui, &row.name, font, p.text, (name_right - name_x).max(10.0));
    let line = paint_vtext(ui, name_x, cy, &g);
    if let Some((icon, tone)) = folder {
        let tint = blaze_ui::icon::tone_color(tone, p);
        let x = icon_x + TREE_ICON_SIZE / 2.0;
        blaze_ui::icon::paint_on_line(ui, x, line, TREE_ICON_SIZE, icon, tint);
    }

    // Clicking a targeted row re-scopes / opens by index. The current folder keeps a
    // (self) target so it stays clickable — harmless, and matches the macOS host.
    if row.clickable {
        let hit = egui::Rect::from_min_max(
            egui::pos2(icon_x, rect.top()),
            egui::pos2(name_right, rect.bottom()),
        );
        let resp = ui.interact(
            hit,
            ui.id().with(("arc_tree", row.index)),
            egui::Sense::click(),
        );
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            actions.push(PanelAction::TreeActivate(row.index));
        }
    }
}

/// The "up to parent" affordance at the top of the tree — a drawn up-left arrow + the parent
/// folder's name; clicking climbs a level. **Outdented** a level left of the depth-0 rows
/// (the arrow drops the chevron-column offset the folders carry) so the parent reads as a
/// level up, not a sibling.
fn up_row(ui: &mut egui::Ui, p: &Palette, parent: &str, actions: &mut Vec<PanelAction>) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), TREE_ROW_H),
        egui::Sense::hover(),
    );
    let cy = rect.center().y;
    let icon_x = rect.left() + TREE_BASE_INDENT;
    draw_up_arrow(
        ui.painter(),
        sq(icon_x + TREE_ICON_SIZE / 2.0, cy, TREE_ICON_SIZE),
        panel_secondary(p),
    );
    let nx = icon_x + TREE_ICON_SIZE + 6.0;
    let g = galley(
        ui,
        parent,
        FontId::new(TREE_NAME_SIZE, FontFamily::Proportional),
        p.text,
        rect.right() - 10.0 - nx,
    );
    paint_vtext(ui, nx, cy, &g);
    let resp = ui.interact(rect, ui.id().with("tree_up"), egui::Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        actions.push(PanelAction::TreeExtendUp);
    }
}

/// One folder row, laid out **by hand** so the chevron, folder icon, name, and count pill
/// all share one vertical center (egui's row auto-centering reads low) and the icon sits in
/// a fixed-width column (so the current folder's open-folder glyph — a wider FA viewBox —
/// still aligns with the closed folders). No selection band (the owner's call): the current
/// folder reads via its accent open-folder icon + a bold name.
fn tree_row(ui: &mut egui::Ui, p: &Palette, row: &fs_tree::Row, actions: &mut Vec<PanelAction>) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), TREE_ROW_H),
        egui::Sense::hover(),
    );
    let cy = rect.center().y;
    let indent = row.depth as f32 * TREE_INDENT + TREE_BASE_INDENT;
    let chev_x = rect.left() + indent;
    // A right-click anywhere on a folder's row, the chevron and the gap before it included,
    // opens its menu (task #286). An archive has none. Sensed first, so the chevron and the
    // name keep their own clicks on top of it.
    let row_hit = ui.interact(
        rect,
        ui.id().with(("tree_row", &row.path)),
        egui::Sense::click(),
    );
    let mut menu = row_hit.secondary_clicked();

    // Chevron column (fixed width so names align with/without a triangle).
    let chev_rect = sq(chev_x + CHEVRON_W / 2.0, cy, CHEVRON_W);
    if row.loading {
        // Not egui's, which has the window drawn as often as it can. A dead share may take minutes, and one this small
        // moves less than a pixel each time.
        draw_spinner(ui, chev_rect.center(), 4.5, 15, p);
    } else if row.has_children {
        let what = if row.expanded { "Collapse" } else { "Expand" };
        let named = format!("{what} {}", row.name);
        let resp = icon_hit(ui, chev_rect, ("chev", &row.path), &named).on_hover_text(what);
        draw_chevron(
            ui.painter(),
            chev_rect,
            icon_tone(resp.hovered(), p),
            row.expanded,
        );
        if resp.clicked() {
            actions.push(PanelAction::TreeToggle(row.path.to_path_buf()));
        }
        menu |= resp.secondary_clicked();
    }

    // Folder (or archive) icon in a fixed column, painted on the name's line below. An archive
    // row (task #108) is a leaf drawn with a zipper glyph; clicking it opens the archive (the
    // core's `fs_tree_open` routes it).
    let icon_x = chev_x + CHEVRON_W + 4.0;
    let open = row.is_current || row.expanded;
    let icon = if row.is_archive {
        Icon::Archive
    } else if open {
        Icon::FolderOpen
    } else {
        Icon::Folder
    };
    let tone = if row.is_current {
        Tone::Accent
    } else {
        Tone::Neutral
    };

    // Count pill on the right; the name truncates into what's left.
    let mut name_right = rect.right() - 10.0;
    if let Some(count) = row.count {
        name_right -= tree_pill(ui, p, count, name_right, cy) + 6.0;
    }
    let name_x = icon_x + TREE_ICON_SIZE + 6.0;
    let font = if row.is_current {
        FontId::new(TREE_NAME_SIZE, FontFamily::Name(blaze_ui::SEMIBOLD.into()))
    } else {
        FontId::new(TREE_NAME_SIZE, FontFamily::Proportional)
    };
    let g = galley(ui, &row.name, font, p.text, (name_right - name_x).max(10.0));
    let line = paint_vtext(ui, name_x, cy, &g);
    let tint = blaze_ui::icon::tone_color(tone, p);
    blaze_ui::icon::paint_on_line(
        ui,
        icon_x + TREE_ICON_SIZE / 2.0,
        line,
        TREE_ICON_SIZE,
        icon,
        tint,
    );

    // Clicking the icon or name opens the folder (loads its photos); the chevron above only
    // browses.
    let open_rect = egui::Rect::from_min_max(
        egui::pos2(icon_x, rect.top()),
        egui::pos2(name_right, rect.bottom()),
    );
    let resp = ui.interact(
        open_rect,
        ui.id().with(("tree_open", &row.path)),
        egui::Sense::click(),
    );
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        actions.push(PanelAction::TreeOpen(row.path.to_path_buf()));
    }
    if (menu || resp.secondary_clicked()) && !row.is_archive {
        actions.push(PanelAction::FolderMenu(row.path.to_path_buf()));
    }
}

/// Draw a photo-count pill ending at `right_x`, its number optically v-centered on `cy` —
/// a **dark, translucent** capsule (high contrast for the light number, unlike the washed
/// `.quaternary` look). Returns its width so the caller reserves the name's room.
fn tree_pill(ui: &egui::Ui, p: &Palette, count: u64, right_x: f32, cy: f32) -> f32 {
    let num = count.to_string();
    // The shared dark-translucent badge look (same as the help keycaps).
    let (bg, num_color) = badge_colors(p);
    let g = galley(
        ui,
        &num,
        FontId::new(10.5, FontFamily::Proportional),
        num_color,
        f32::INFINITY,
    );
    let pill_w = g.size().x + 12.0;
    let pill_h = 16.0;
    let pill = egui::Rect::from_min_size(
        egui::pos2(right_x - pill_w, cy - pill_h / 2.0),
        egui::vec2(pill_w, pill_h),
    );
    crate::sdf_rect::round_rect(ui, pill, pill_h / 2.0, bg, 0.0, Color32::TRANSPARENT);
    paint_vtext(ui, pill.center().x - g.size().x / 2.0, cy, &g);
    pill_w
}

// ── Thumbnails strip (task #83) ───────────────────────────────────────────────
//
// The left pane's second tab: a scrollable vertical strip of neighbor thumbnails, click to
// jump, auto-follow, fixed uniform 3:2 cells, type badges, session rotation at draw, a
// broken-image glyph for failed items. Pixels come from the core's RAM-only thumb store
// (`core.thumbs.cache`), pulled once per cell into an egui texture (freed on leave). Unlike
// the other panels this reads `&AppCore` directly (not a pure snapshot) because it needs live
// pixel access + the shell's texture cache — so `render_overlay_frame` calls it AFTER `build`,
// inside the same egui frame. The per-cell metadata reads mirror the macOS FFI accessors
// (`blaze-mac-ffi`'s `thumb_name`/`thumb_badge`/`thumb_rotation`/`thumb_failed`); keep the two in
// step until a future refactor promotes them to shared `AppCore` methods.

/// Strip side inset (also the gap that leaves room for the scrollbar on the right).
const STRIP_PAD: f32 = 8.0;
/// The cell's own inner padding around the photo (macOS parity: ONE cell card, the photo
/// breathes inside it).
const CELL_INNER_PAD: f32 = 7.0;
/// The label band's gaps run tighter than the image margin (4 vs 7): the caption's own leading
/// adds ~3pt of air, so equal constants read bottom-heavy (owner note, macOS round).
const LABEL_GAP: f32 = 4.0;
const LABEL_HEIGHT: f32 = 15.0;
/// Gap below each cell card (the strip's inter-cell rhythm).
const CELL_GAP: f32 = 6.0;
/// Cell card + inner image-box corner radii (macOS parity: 8 / 5).
const CELL_RADIUS: f32 = 8.0;
/// The caption + placeholder/badge glyph sizes.
const THUMB_LABEL_SIZE: f32 = 11.5;
const THUMB_PLACEHOLDER_ICON: f32 = 26.0;
const THUMB_BADGE_ICON: f32 = 11.0;

/// The winit shell's per-strip state (lives on `App`, survives across frames): an egui texture
/// cache keyed by `(item, entry generation)` — pull-once, freed when a cell leaves
/// visible+overscan (dropping a `TextureHandle` frees its GPU texture) — plus the scroll
/// bookkeeping the FollowState handshake and user-scroll detection need.
#[derive(Default)]
pub struct ThumbStripState {
    textures: HashMap<(usize, u64), egui::TextureHandle>,
    /// Last vertical scroll offset — a change we didn't program is the user grabbing the strip.
    last_offset: Option<f32>,
    /// The last item a follow-scroll centered (reserved for the smooth-vs-snap rule; v1 snaps).
    last_centered: Option<usize>,
    /// The last `(visible, overscan)` range reported, so the core is signalled only on change.
    last_viewport: Option<((usize, usize), (usize, usize))>,
    /// The deck the strip was last drawn for (`AppCore::text_gen`, which moves only when a deck
    /// is replaced, not as a scan streams more in): a new one (a folder opened from the path bar
    /// or the tree) starts the strip over at its current item and reports its viewport afresh.
    deck: Option<(u64, bool)>,
    /// How many cells it drew. With fewer of them the strip can move by itself.
    count: usize,
    /// The path bar's steps and their ids, kept until the deck or its path changes (task #185).
    crumbs: Option<CachedCrumbs>,
}

/// The path bar's steps for one deck and path, with the widget id each takes (hashing a deep path
/// every redraw is the cost this saves).
struct CachedCrumbs {
    deck: u64,
    path: PathBuf,
    crumbs: Vec<blaze_app_core::fs_tree::Crumb>,
    ids: Vec<egui::Id>,
}

/// The shared left-pane tab bar (Folders | Thumbnails) — the Inspector's segmented control
/// with two segments, drawn into the header so the pills, icons, and labels share one vertical
/// center. `selected` is the tab the hosting panel is showing (never stale: the mount
/// condition encodes it). Only a click on the *other* tab pushes an action, so applying it
/// never toggle-closes the pane (macOS `showLeftTab` parity). Below ~233pt the icons hide and
/// the labels stay (the macOS compact rule).
fn left_pane_tabs(
    ui: &mut egui::Ui,
    p: &Palette,
    header_rect: egui::Rect,
    cy: f32,
    controls_left: f32,
    // A book with contents has a tab for them.
    (selected, book): (LeftTab, bool),
    actions: &mut Vec<PanelAction>,
) {
    // Three modes as the pane narrows (owner request): icon + label (wide), label-only (middle
    // band — icons dropped), icon-only (near the floor — labels dropped). "Thumbnails" is the
    // long word that drives the steps.
    // A third word needs its room.
    let w = header_rect.width() * if book { 2.0 / 3.0 } else { 1.0 };
    let show_label = w >= TAB_LABEL_ONLY_MIN;
    let show_icon = w >= TAB_ICON_LABEL_MIN || !show_label;
    // Three signs alone say too little: the one that's open keeps its word.
    let named = |tab| show_label || (book && tab == selected && header_rect.width() >= 190.0);
    let tabs = [
        (LeftTab::Folders, "Folders", Icon::Folder),
        (LeftTab::Thumbnails, "Thumbnails", Icon::Images),
        (LeftTab::Contents, "Contents", Icon::TableList),
    ];
    let tabs = &tabs[..if book { 3 } else { 2 }];
    let font = FontId::new(12.5, FontFamily::Proportional);
    let seg_pad = if show_label { 10.0 } else { 8.0 };
    let icon_sz = 12.5;
    let icon_gap = 5.0;
    let track_h = 24.0;
    // Natural segment widths for the chosen content.
    let natural: Vec<f32> = tabs
        .iter()
        .map(|(tab, l, _)| {
            let icon_part = if show_icon { icon_sz } else { 0.0 };
            let label_part = if named(*tab) {
                let gap = if show_icon { icon_gap } else { 0.0 };
                gap + galley(ui, l, font.clone(), Color32::PLACEHOLDER, f32::INFINITY)
                    .size()
                    .x
            } else {
                0.0
            };
            icon_part + label_part + seg_pad * 2.0
        })
        .collect();
    let track_left = header_rect.left() + HEADER_PAD_H;
    // Scale everything down if it wouldn't fit before the ✕ — the tab bar never overflows the
    // panel, however narrow it's dragged (it just shrinks the pills).
    let avail = (controls_left - 8.0 - track_left).max(40.0);
    let natural_total = natural.iter().sum::<f32>() + 4.0;
    let scale = (avail / natural_total).min(1.0);
    let widths: Vec<f32> = natural.iter().map(|w| w * scale).collect();
    let total = natural_total * scale;
    let track = egui::Rect::from_min_size(
        egui::pos2(track_left, cy - track_h / 2.0),
        egui::vec2(total, track_h),
    );
    crate::sdf_rect::round_rect(ui, track, 7.0, quaternary(p), 0.0, Color32::TRANSPARENT);
    let mut x = track_left + 2.0 * scale;
    for ((tab, label, icon), w) in tabs.iter().zip(&widths) {
        let seg = egui::Rect::from_min_size(
            egui::pos2(x, track.top() + 2.0),
            egui::vec2(*w, track_h - 4.0),
        );
        let resp = ui.interact(seg, ui.id().with(("ltab", *label)), egui::Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let is_sel = *tab == selected;
        named_tab(ui, &resp, label, is_sel);
        if is_sel {
            crate::sdf_rect::round_rect(ui, seg, 5.0, p.accent, 0.0, Color32::TRANSPARENT);
        }
        let color = if is_sel {
            p.on_accent
        } else {
            panel_secondary(p)
        };
        match (show_icon, named(*tab)) {
            // Icon + label: center the [icon · gap · label] group.
            (true, true) => {
                let g = galley(ui, label, font.clone(), color, f32::INFINITY);
                let group_w = icon_sz + icon_gap + g.size().x;
                let gx = seg.center().x - group_w / 2.0;
                blaze_ui::icon::paint_with_label(ui, gx, cy, *icon, icon_sz, color, icon_gap, &g);
            }
            // Label only (icons dropped in the middle band).
            (false, true) => {
                let g = galley(ui, label, font.clone(), color, f32::INFINITY);
                paint_vtext(ui, seg.center().x - g.size().x / 2.0, cy, &g);
            }
            // Icon only (labels dropped near the floor).
            _ => {
                blaze_ui::icon::paint_tinted(ui, sq(seg.center().x, cy, icon_sz), *icon, color);
            }
        }
        let resp = match named(*tab) {
            true => resp,
            false => resp.on_hover_text(*label),
        };
        if resp.clicked() && !is_sel {
            actions.push(PanelAction::SelectLeftTab(*tab));
        }
        x += w;
    }
}

/// Which edge of a panel carries the drag handle. The left pane grows from its **right** edge
/// (drag right → wider); the right-anchored Inspector grows from its **left** edge (drag left →
/// wider — the opposite sign).
#[derive(Clone, Copy, PartialEq)]
enum ResizeEdge {
    Right,
    Left,
}

/// A drag handle on a panel edge, shared by the left pane (right edge) and the Inspector (left
/// edge) — one knob idiom. Spans the panel's content height (call it **last** inside the content
/// so `ui.min_rect()` already covers the whole panel). Returns the new clamped width when
/// dragged, **and** the handle's strip rect (egui points) so the shell can own the resize cursor
/// geometrically — egui's per-frame hover cursor lags crossing in from the photo, which was the
/// flicker. A hairline grip shows on hover/drag. Sits on the outer few px so it beats the
/// scrollbar only at the very edge.
fn resize_handle(
    ui: &mut egui::Ui,
    p: &Palette,
    cur_width: f32,
    edge: ResizeEdge,
    min: f32,
    max: f32,
) -> (Option<f32>, egui::Rect) {
    let rect = ui.min_rect();
    let grab = 7.0;
    let strip = match edge {
        ResizeEdge::Right => egui::Rect::from_min_max(
            egui::pos2(rect.right() - grab, rect.top()),
            egui::pos2(rect.right(), rect.bottom()),
        ),
        ResizeEdge::Left => egui::Rect::from_min_max(
            egui::pos2(rect.left(), rect.top()),
            egui::pos2(rect.left() + grab, rect.bottom()),
        ),
    };
    let resp = ui.interact(
        strip,
        ui.id().with(("resize", edge == ResizeEdge::Left)),
        egui::Sense::drag(),
    );
    // For a screen reader: the edge that sets the panel's width (task #416).
    ui.ctx().accesskit_node_builder(resp.id, |b| {
        b.set_role(egui::accesskit::Role::Splitter);
        b.set_name("Panel width");
    });
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        let col = if resp.dragged() {
            p.accent
        } else {
            p.text_secondary.gamma_multiply(0.6)
        };
        let vx = match edge {
            ResizeEdge::Right => rect.right() - 2.0,
            ResizeEdge::Left => rect.left() + 2.0,
        };
        ui.painter().vline(
            vx,
            (rect.top() + 8.0)..=(rect.bottom() - 8.0),
            Stroke::new(2.0_f32, col),
        );
    }
    let new_width = resp.dragged().then(|| {
        // Right edge grows with a rightward drag; the left-anchored-on-the-right Inspector grows
        // with a leftward drag, so its delta is negated.
        let delta = match edge {
            ResizeEdge::Right => resp.drag_delta().x,
            ResizeEdge::Left => -resp.drag_delta().x,
        };
        (cur_width + delta).clamp(min, max)
    });
    (new_width, strip)
}

/// Render the Thumbnails strip. `pending_scroll` is the follow command the shell already took
/// from the core (target item + generation) — applied as a snap this frame.
#[allow(clippy::too_many_arguments)]
pub fn thumbs_panel(
    ctx: &egui::Context,
    core: &AppCore,
    state: &mut ThumbStripState,
    dark: bool,
    alpha: u8,
    (left_inset, top_inset): (f32, f32),
    pane_width: f32,
    fade: f32,
    pending_scroll: Option<(usize, u64)>,
    actions: &mut Vec<PanelAction>,
) {
    let p = Palette::new(dark);
    // Cells, not photos: the Selected view leaves some out (task #259).
    let count = core.strip_len();
    let current = core.strip_current();
    let screen = ctx.screen_rect();
    let photo =
        egui::Rect::from_min_max(screen.min + egui::vec2(left_inset, top_inset), screen.max);
    let max_h = panel_max_height(photo, 200.0, 0.0);
    // A new deck, or the other view of it: forget the scroll and viewport, and center the current
    // item.
    let deck = (core.text_gen, core.selection.only);
    let new_deck = state.deck.replace(deck) != Some(deck);
    if new_deck {
        state.last_viewport = None;
        state.last_offset = None;
    }
    let recenter = new_deck.then_some(current).flatten();

    // Fixed 3:2 landscape cell (macOS parity) so rotation never reflows the strip and
    // scroll↔index stays O(1). Width is derived from the live (resizable) pane width.
    let cell_width = (pane_width - 2.0 * STRIP_PAD).max(80.0);
    let box_width = cell_width - 2.0 * CELL_INNER_PAD;
    let box_height = (box_width * 2.0 / 3.0).round();
    let cell_height = box_height + CELL_INNER_PAD + LABEL_HEIGHT + 2.0 * LABEL_GAP;
    let row_pitch = cell_height + CELL_GAP;

    // Collected inside the scroll closure, applied after so `actions` isn't double-borrowed.
    let mut keep: std::collections::HashSet<(usize, u64)> = std::collections::HashSet::new();
    let mut clicked: Option<usize> = None;
    let mut selected: Option<usize> = None;
    let mut new_range: Option<(usize, usize)> = None;

    sdf_panel(
        ctx,
        &p,
        alpha,
        "blaze_thumbs",
        Align2::LEFT_TOP,
        in_photo(ctx, photo, Align2::LEFT_TOP, egui::vec2(EDGE, EDGE)),
        max_h,
        PANEL_RADIUS,
        egui::Margin::ZERO,
        fade,
        |ui| {
            ui.set_width(pane_width);
            ui.set_max_width(pane_width);
            ui.spacing_mut().item_spacing.y = 0.0;
            let (rect, cy, controls_left, _copy, close) = header_bar(ui, &p, None);
            left_pane_tabs(
                ui,
                &p,
                rect,
                cy,
                controls_left,
                (LeftTab::Thumbnails, core.book_has_contents()),
                actions,
            );
            if close {
                actions.push(PanelAction::CloseThumbs);
            }
            groove(ui, &p);
            let mut bar_h = path_bar(ui, &p, core, state, actions);
            bar_h += selection::filter_bar(ui, &p, core, actions);
            let foot = selection::Foot::new(ui, pane_width, max_h);
            bar_h += foot.height(core);

            // The strip body: a virtualized ScrollArea over uniform-pitch rows. Fit it to the
            // deck, capped at the available height, then scroll. `clip_rect_margin = 0` so
            // scrolled-out rows don't bleed a sliver past the panel (the tree's lesson).
            let content_h = match count {
                0 if core.selection.only => 170.0,
                _ => count as f32 * row_pitch + 8.0,
            };
            let body_h = content_h.min(max_h - HEADER_H - 1.0 - bar_h).max(60.0);
            ui.visuals_mut().clip_rect_margin = 0.0;

            // A pending follow-scroll centers the target row this frame (snap; smooth is a
            // later polish). We set the offset ourselves, so the resulting movement is NOT
            // treated as a user scroll below.
            let target_off = pending_scroll
                .map(|(item, _)| item)
                .or(recenter)
                .map(|item| (item as f32 * row_pitch + row_pitch / 2.0 - body_h / 2.0).max(0.0));

            let mut area = egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(body_h)
                .min_scrolled_height(body_h);
            if let Some(off) = target_off {
                area = area.vertical_scroll_offset(off);
            }
            let out = area.show_rows(ui, row_pitch, count.max(1), |ui, row_range| {
                if count == 0 {
                    if core.selection.only {
                        selection::nothing(ui, &p, core);
                    }
                    return;
                }
                new_range = Some((row_range.start, row_range.end.saturating_sub(1)));
                for cell in row_range {
                    let Some(i) = core.strip_item(cell) else {
                        continue;
                    };
                    let (row_rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_pitch),
                        egui::Sense::hover(),
                    );
                    let card = egui::Rect::from_min_size(
                        egui::pos2(row_rect.left() + STRIP_PAD, row_rect.top()),
                        egui::vec2(cell_width, cell_height),
                    );
                    thumb_cell(
                        ui,
                        &p,
                        core,
                        state,
                        i,
                        current == Some(cell),
                        card,
                        box_width,
                        box_height,
                        &mut keep,
                        &mut clicked,
                    );
                    let on = core.is_selected(i);
                    let selecting = !core.selection.is_empty();
                    if selection::circle(ui, i, card, box_width, on, selecting) {
                        selected = Some(i);
                    }
                }
            });

            // User-scroll detection: an offset change we did NOT program is the user grabbing
            // the strip → detach auto-follow (generation-fenced, like the SwiftUI shell).
            let off = out.state.offset.y;
            let same = std::mem::replace(&mut state.count, count) == count;
            if target_off.is_none() && same {
                if let Some(prev) = state.last_offset {
                    if (prev - off).abs() > 0.5 {
                        actions.push(PanelAction::ThumbUserScrolled);
                    }
                }
            }
            state.last_offset = Some(off);
            selection::foot(ui, &p, core, foot, pane_width, actions);

            let (w, zone) = resize_handle(
                ui,
                &p,
                pane_width,
                ResizeEdge::Right,
                PANE_WIDTH_MIN,
                PANE_WIDTH_MAX,
            );
            if let Some(w) = w {
                actions.push(PanelAction::SetPaneWidth(w));
            }
            actions.push(PanelAction::PaneResizeZone(zone));
        },
    );

    // The follow handshake: we centered the target this frame, so tell FollowState its
    // animation landed (stale generations are ignored by the core).
    if let Some((item, gen)) = pending_scroll {
        state.last_centered = Some(item);
        actions.push(PanelAction::ThumbScrollDone(gen));
    }
    if let Some(i) = clicked {
        actions.push(PanelAction::ThumbClick(i));
    }
    if let Some(i) = selected {
        actions.push(PanelAction::ThumbSelect(i));
    }
    if let Some((lo, hi)) = new_range {
        let rows = (hi - lo) + 1;
        let over = rows * 2;
        let over_lo = lo.saturating_sub(over);
        let over_hi = (hi + over).min(count.saturating_sub(1));
        let vp = ((lo, hi), (over_lo, over_hi));
        if state.last_viewport != Some(vp) {
            state.last_viewport = Some(vp);
            actions.push(PanelAction::ThumbViewport {
                visible: (lo, hi),
                overscan: (over_lo, over_hi),
            });
        }
    }
    // Free textures for cells no longer in demand (kept = materialized this frame).
    state.textures.retain(|k, _| keep.contains(k));
}

/// The strip with a selection, for `--settings-shot --tab=selection`: `PB_SHOT_ONLY=1` shows only what's
/// selected, `PB_SHOT_NONE=1` selects nothing, `PB_SHOT_PANE` sets the width.
pub fn selection_shot(ctx: &egui::Context, dark: bool) {
    let set = |name: &str| std::env::var(name).ok();
    let core = selection::sample(set("PB_SHOT_NONE").is_none(), set("PB_SHOT_ONLY").is_some());
    let width = set("PB_SHOT_PANE").and_then(|w| w.parse().ok());
    let width = width.unwrap_or(TREE_WIDTH);
    ctx.style_mut(|s| s.animation_time = 0.0); // the picture is of the end of it
    let mut strip = ThumbStripState::default();
    let actions = &mut Vec::new();
    thumbs_panel(
        ctx,
        &core,
        &mut strip,
        dark,
        235,
        (0.0, 0.0),
        width,
        1.0,
        None,
        actions,
    );
    let (p, at) = (Palette::new(dark), egui::Vec2::ZERO);
    // `PB_SHOT_HERE=0`: the photo on screen isn't checked.
    let here = core.selected_here() && set("PB_SHOT_HERE").is_none_or(|v| v != "0");
    let mut count = Count::snapshot(&core);
    if let Some(count) = count.as_mut().filter(|_| !here) {
        count.labels[1] = count.labels[1].replace("Uncheck", "Check");
    }
    let photo = ctx.screen_rect().translate(at);
    selection::corner(ctx, &p, 235, (photo, 0.0), here, count.as_ref(), actions);
}

/// The Thumbnails path bar (task #185) under the tab header: where the current photo is, from
/// its drive or share down, each folder above it a click away (`blaze_ui::breadcrumb`; the steps
/// and which may open come from `AppCore::breadcrumb_crumbs`). Absent on an empty deck. Returns the height it took, its divider included.
fn path_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    state: &mut ThumbStripState,
    actions: &mut Vec<PanelAction>,
) -> f32 {
    use blaze_app_core::fs_tree::CrumbKind;
    // Made once per deck and path, not per frame: the overlay redraws often and paths can be
    // deep. A new deck (a PDF opened where a folder was) remakes them even at the same path.
    let path = core.breadcrumb_path();
    let fresh = state
        .crumbs
        .as_ref()
        .is_some_and(|c| c.deck == core.text_gen && Some(&c.path) == path.as_ref());
    if !fresh {
        state.crumbs = path.map(|path| {
            let crumbs = core.breadcrumb_crumbs();
            let ids = crumbs.iter().map(|c| egui::Id::new(&c.path)).collect();
            CachedCrumbs {
                deck: core.text_gen,
                path,
                crumbs,
                ids,
            }
        });
    }
    let Some(CachedCrumbs { crumbs, ids, .. }) = state.crumbs.as_ref() else {
        return 0.0;
    };
    let Some(last) = crumbs.last() else {
        return 0.0;
    };
    let keep_parent = matches!(last.kind, CrumbKind::Document | CrumbKind::Archive);
    let steps: Vec<blaze_ui::breadcrumb::Step> = crumbs
        .iter()
        .enumerate()
        .map(|(i, c)| blaze_ui::breadcrumb::Step {
            label: &c.name,
            icon: match c.kind {
                CrumbKind::Archive => Icon::Archive,
                CrumbKind::Document => Icon::File,
                // The current folder opens like the tree's current row.
                CrumbKind::Folder if i == crumbs.len() - 1 => Icon::FolderOpen,
                CrumbKind::Folder => Icon::Folder,
            },
            opens: c.opens,
            id: ids[i],
        })
        .collect();
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), blaze_ui::breadcrumb::HEIGHT),
        egui::Sense::hover(),
    );
    let inner = rect.shrink2(egui::vec2(STRIP_PAD, 0.0));
    if let Some(i) = blaze_ui::breadcrumb::breadcrumb(ui, p, inner, &steps, keep_parent) {
        actions.push(PanelAction::OpenBreadcrumb(crumbs[i].path.clone()));
    }
    groove(ui, p);
    blaze_ui::breadcrumb::HEIGHT + 1.0
}

/// One fixed-size strip cell drawn into `card`: the translucent card, the thumb fit-within a
/// letterbox box (session rotation at draw), a type badge, the current/hover highlight, and
/// the middle-truncated filename below. A cached thumb is uploaded once into `state.textures`
/// (keyed by the entry generation) and its key recorded in `keep` so it survives eviction.
#[allow(clippy::too_many_arguments)]
fn thumb_cell(
    ui: &mut egui::Ui,
    p: &Palette,
    core: &AppCore,
    state: &mut ThumbStripState,
    i: usize,
    is_current: bool,
    card: egui::Rect,
    box_width: f32,
    box_height: f32,
    keep: &mut std::collections::HashSet<(usize, u64)>,
    clicked: &mut Option<usize>,
) {
    let resp = ui.interact(card, ui.id().with(("thumbcell", i)), egui::Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        *clicked = Some(i);
    }

    // The card: one translucent rounded rect + hairline border; current tints accent.
    let (fill, border, border_w) = if is_current {
        (
            p.accent.gamma_multiply(0.24),
            p.accent.gamma_multiply(0.85),
            1.5,
        )
    } else if hovered {
        (p.text_secondary.gamma_multiply(0.12), separator(p), 1.0)
    } else {
        (quaternary(p).gamma_multiply(0.5), separator(p), 1.0)
    };
    crate::sdf_rect::round_rect(ui, card, CELL_RADIUS, fill, border_w, border);

    // The letterbox image box, inset by the inner pad.
    let box_rect = egui::Rect::from_min_size(
        egui::pos2(card.left() + CELL_INNER_PAD, card.top() + CELL_INNER_PAD),
        egui::vec2(box_width, box_height),
    );

    // An archive door has no thumbnail to decode — its frame is a 1×1 transparent
    // sentinel (task #105), so the normal path below would draw an empty cell. Draw the
    // same artwork the door card uses, from the shell's one cached texture; the strip
    // never sees the ring, so this costs nothing but a draw call.
    if core.item_archive_kind(i).is_some() {
        if let Some((tex, w, h)) = door_art_texture(ui.ctx()) {
            draw_thumb_image(ui, box_rect, tex, w, h, 0);
        }
    } else if core.thumb_is_an_icon(i) {
        // A text has no picture of its own, and its frame is a clear pixel, too. So has a book, until its cover is there.
        blaze_ui::icon::paint(
            ui,
            sq(
                box_rect.center().x,
                box_rect.center().y,
                THUMB_PLACEHOLDER_ICON,
            ),
            Icon::FileLines,
            Tone::Neutral,
            p,
        );
    } else if let Some(e) = core.thumbs.cache.get(i) {
        let key = (i, e.gen);
        keep.insert(key);
        let tex_id = state
            .textures
            .entry(key)
            .or_insert_with(|| {
                let img = egui::ColorImage::from_rgba_unmultiplied(
                    [e.w as usize, e.h as usize],
                    &e.payload.rgba,
                );
                ui.ctx().load_texture(
                    format!("blaze_thumb_{}_{}", i, e.gen),
                    img,
                    egui::TextureOptions::LINEAR,
                )
            })
            .id();
        draw_thumb_image(
            ui,
            box_rect,
            tex_id,
            e.w,
            e.h,
            thumb_rotation_quarter(core, i),
        );
    } else if core.thumbs.away.contains(&i) {
        // Only in the cloud, and a small picture isn't worth a download. It comes once somebody has looked at the photo.
        blaze_ui::icon::paint(
            ui,
            sq(
                box_rect.center().x,
                box_rect.center().y,
                THUMB_PLACEHOLDER_ICON,
            ),
            Icon::Cloud,
            Tone::Neutral,
            p,
        );
    } else if thumb_is_failed(core, i) {
        // Broken-image glyph (approximate: the images icon in a warning tone).
        blaze_ui::icon::paint(
            ui,
            sq(
                box_rect.center().x,
                box_rect.center().y,
                THUMB_PLACEHOLDER_ICON,
            ),
            Icon::Images,
            Tone::Warning,
            p,
        );
    } else {
        // Not decoded yet: a faint placeholder glyph (correct behavior while cold, plan §3).
        blaze_ui::icon::paint_tinted(
            ui,
            sq(
                box_rect.center().x,
                box_rect.center().y,
                THUMB_PLACEHOLDER_ICON,
            ),
            Icon::Images,
            panel_secondary(p).gamma_multiply(0.35),
        );
    }

    // Type badge (video / Live Photo / animation), bottom-left of the image box.
    let badge = thumb_badge_kind(core, i);
    if badge != 0 {
        let icon = match badge {
            1 => Icon::Play,
            2 => Icon::LivePhoto,
            4 => Icon::Waveform,
            _ => Icon::Film,
        };
        let r = 10.0;
        let c = egui::pos2(box_rect.left() + r + 3.0, box_rect.bottom() - r - 3.0);
        ui.painter()
            .circle_filled(c, r, Color32::from_black_alpha(115));
        blaze_ui::icon::paint_tinted(ui, sq(c.x, c.y, THUMB_BADGE_ICON), icon, Color32::WHITE);
    }

    // Filename band: middle-truncated, centered under the image, dimmer unless current.
    let label_cy = card.top() + CELL_INNER_PAD + box_height + LABEL_GAP + LABEL_HEIGHT / 2.0;
    let color = if is_current {
        p.text
    } else {
        panel_secondary(p)
    };
    let font = FontId::new(THUMB_LABEL_SIZE, FontFamily::Proportional);
    let name = thumb_display_name(core, i);
    let g = middle_truncate(ui, &name, font, color, box_width);
    let gx = card.left() + CELL_INNER_PAD + (box_width - g.size().x) / 2.0;
    paint_vtext(ui, gx, label_cy, &g);
}

/// Draw a thumbnail texture aspect-fit inside `box_rect`, applying the session rotation
/// (`quarter` clockwise 90° turns) at draw. Fixed cells: the rotated image still letterboxes
/// inside the box (its fitting box swaps for odd quarters), so nothing reflows.
fn draw_thumb_image(
    ui: &egui::Ui,
    box_rect: egui::Rect,
    tex_id: egui::TextureId,
    w: u32,
    h: u32,
    quarter: u8,
) {
    let aspect = w.max(1) as f32 / h.max(1) as f32;
    // For an odd quarter turn the image is fit into a box with swapped extents first, so once
    // rotated it fills the real box (macOS: frame(swapped) → rotate → frame(box)).
    let (avail_w, avail_h) = if quarter % 2 == 1 {
        (box_rect.height(), box_rect.width())
    } else {
        (box_rect.width(), box_rect.height())
    };
    let (fw, fh) = fit_within(aspect, avail_w, avail_h);
    let unrot = egui::Rect::from_center_size(box_rect.center(), egui::vec2(fw, fh));
    if quarter == 0 {
        ui.painter().image(
            tex_id,
            unrot,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let angle = quarter as f32 * std::f32::consts::FRAC_PI_2;
        egui::Image::new(egui::load::SizedTexture::new(tex_id, unrot.size()))
            .rotate(angle, egui::Vec2::splat(0.5))
            .paint_at(ui, unrot);
    }
}

/// Fit an `aspect` (w/h) rectangle within `max_w × max_h`, preserving aspect (letterbox).
fn fit_within(aspect: f32, max_w: f32, max_h: f32) -> (f32, f32) {
    let mut w = max_w;
    let mut h = w / aspect;
    if h > max_h {
        h = max_h;
        w = h * aspect;
    }
    (w, h)
}

/// A single-line galley for `name`, **middle**-truncated with an ellipsis to `max_w` (so a
/// file's extension survives, unlike egui's end-ellipsis). Names are short, so the shrink loop
/// is cheap; the overlay is retained (re-rendered on change, not per frame) regardless.
fn middle_truncate(
    ui: &egui::Ui,
    name: &str,
    font: FontId,
    color: Color32,
    max_w: f32,
) -> std::sync::Arc<egui::Galley> {
    let full = galley(ui, name, font.clone(), color, f32::INFINITY);
    if full.size().x <= max_w {
        return full;
    }
    let chars: Vec<char> = name.chars().collect();
    let n = chars.len();
    for keep in (2..n).rev() {
        let head = keep.div_ceil(2);
        let tail = keep / 2;
        let s: String = chars[..head]
            .iter()
            .chain(std::iter::once(&'…'))
            .chain(chars[n - tail..].iter())
            .collect();
        let cand = galley(ui, &s, font.clone(), color, f32::INFINITY);
        if cand.size().x <= max_w {
            return cand;
        }
    }
    galley(ui, "…", font, color, f32::INFINITY)
}

/// The cell's display filename — the basename of the item's name/path (mirrors the macOS FFI
/// `thumb_name`).
fn thumb_display_name(core: &AppCore, i: usize) -> String {
    core.thumbnail_name(i)
}

/// Item-type badge: 0 none, 1 video, 2 Live Photo, 3 animated, 4 audio (mirrors the macOS FFI
/// `thumb_badge`). Live/animated appear once their lazily-filled caches know; video is always
/// known from the item kind.
fn thumb_badge_kind(core: &AppCore, i: usize) -> u8 {
    if core.item_is_audio(i) {
        return 4; // a song or a recording (task #179)
    }
    if matches!(
        blaze_app_core::video::item_kind(core.source.as_ref(), i),
        blaze_app_core::LibraryItemKind::Video(_)
    ) {
        return 1;
    }
    if matches!(core.live_motion_cache.get(&i), Some(Some(_))) {
        return 2;
    }
    if core
        .meta_cache
        .get(&i)
        .is_some_and(|m| m.animated.is_some())
    {
        return 3;
    }
    0
}

/// The item's session rotation override in clockwise quarter turns (0..=3) — applied at draw
/// (mirrors the macOS FFI `thumb_rotation`).
fn thumb_rotation_quarter(core: &AppCore, i: usize) -> u8 {
    match core.rotations.get(&i) {
        Some(blaze_render::Rotation::R90) => 1,
        Some(blaze_render::Rotation::R180) => 2,
        Some(blaze_render::Rotation::R270) => 3,
        _ => 0,
    }
}

/// Whether the item's decode failed — the broken-image glyph, never a spinner (mirrors the
/// macOS FFI `thumb_failed`: display failures OR thumb-fill failures).
fn thumb_is_failed(core: &AppCore, i: usize) -> bool {
    core.failed.contains(&i) || core.thumbs.failed.contains(&i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_app_core::settings::InfoLineAlign;

    /// Where each text of the welcome screen is drawn in a window of this size.
    fn welcome_texts(size: egui::Vec2, change: fn(&mut WelcomePanel)) -> Vec<(String, egui::Rect)> {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        blaze_ui::apply_style(&ctx, true);
        let mut welcome = WelcomePanel {
            file_key: "O".into(),
            folder_key: "Shift+O".into(),
            next_key: "Space".into(),
            prev_key: "Backspace".into(),
            message_up: false,
            browse_key: None,
            browse_open: false,
            browse: false,
            drops: true,
        };
        change(&mut welcome);
        let mut painted = egui::FullOutput::default();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            painted = ctx.run(input, |ctx| {
                welcome_panel(
                    ctx,
                    &Palette::new(true),
                    &welcome,
                    ctx.screen_rect(),
                    &mut Vec::new(),
                );
            });
        }
        painted
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_string(),
                    egui::Rect::from_min_size(t.pos, t.galley.size()),
                )),
                _ => None,
            })
            .collect()
    }

    /// Where nothing dropped on the window arrives (Wayland, task #375), the screen doesn't offer it; the buttons stay.
    #[test]
    fn the_drop_line_is_only_where_a_drop_arrives() {
        let size = egui::vec2(800.0, 600.0);
        let has = |texts: &[(String, egui::Rect)], s: &str| texts.iter().any(|(t, _)| t == s);
        let with = welcome_texts(size, |_| {});
        assert!(has(&with, "or drag and drop here"));
        let without = welcome_texts(size, |w| w.drops = false);
        assert!(!has(&without, "or drag and drop here"));
        assert!(has(&without, "Open File"));
    }

    #[test]
    fn the_blank_window_keeps_the_navigation_keys_at_the_bottom() {
        let texts = welcome_texts(egui::vec2(1000., 700.), |_| {});
        let at = |text: &str| {
            texts
                .iter()
                .find(|(t, _)| t == text)
                .unwrap_or_else(|| panic!("{text} isn't shown"))
                .1
        };
        // The buttons and the line under them are centred without the tips.
        let (file, drop) = (at("Open File"), at("or drag and drop here"));
        assert!(
            (file.top() + drop.bottom() - 700.).abs() < 24.,
            "{file} {drop}"
        );
        // The tips are at the bottom, each key before its word, centred under the heading.
        let row = ["Space", "Next", "Backspace", "Previous"].map(at);
        assert!(
            row.windows(2).all(|w| w[0].right() < w[1].left()),
            "{row:?}"
        );
        assert!(row
            .iter()
            .all(|r| r.bottom() > 700. - 48. && r.bottom() < 700. - 16.));
        let heading = at("Navigation");
        assert!(heading.bottom() < row[0].top() && heading.top() > drop.bottom() + 100.);
        assert!((heading.center().x - 500.).abs() < 2., "{heading}");
        assert!(
            (row[0].left() + row[3].right() - 1000.).abs() < 12.,
            "{row:?}"
        );
    }

    #[test]
    fn the_navigation_keys_give_way() {
        let has = |texts: &[(String, egui::Rect)], text: &str| texts.iter().any(|(t, _)| t == text);
        // To a message, which appears in the same place.
        let texts = welcome_texts(egui::vec2(1000., 700.), |w| w.message_up = true);
        assert!(has(&texts, "Open File") && !has(&texts, "Navigation") && !has(&texts, "Space"));
        // In a window too short for both.
        let texts = welcome_texts(egui::vec2(600., 220.), |_| {});
        assert!(has(&texts, "Open File") && !has(&texts, "Navigation") && !has(&texts, "Space"));
        let texts = welcome_texts(egui::vec2(520., 360.), |_| {});
        assert!(has(&texts, "Navigation"));
        // A command without a key, and a heading with nothing under it.
        let texts = welcome_texts(egui::vec2(1000., 700.), |w| w.prev_key.clear());
        assert!(has(&texts, "Next") && !has(&texts, "Previous"));
        let texts = welcome_texts(egui::vec2(1000., 700.), |w| {
            w.prev_key.clear();
            w.next_key.clear();
        });
        assert!(!has(&texts, "Navigation"));
    }

    #[test]
    fn export_footer_stays_visible_and_clickable_in_a_short_window() {
        use blaze_app_core::export_panel::{ExportSettings, PanelSource};
        for scale in [1., 1.25, 2., 2.5] {
            let ctx = egui::Context::default();
            blaze_ui::install_fonts(&ctx);
            blaze_ui::apply_style(&ctx, true);
            ctx.set_pixels_per_point(scale);
            let mut ex = ExportPanel::build(
                ExportSettings {
                    strip_metadata: false,
                    ..Default::default()
                },
                Some(PanelSource {
                    name: "Summer.jpg".into(),
                    frame: None,
                    dims: Some((2880, 2600)),
                    blocked: None,
                }),
            );
            ex.preview.status =
                blaze_app_core::export_preview::PreviewStatus::Ready { bytes: 125_000 };
            let size = ex.preview.size_text();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 360.));
            let mut actions = vec![];
            let mut draw = |screen, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        export_panel(
                            ctx,
                            &Palette::new(true),
                            255,
                            ctx.screen_rect().with_min_y(44.),
                            40.,
                            &ex,
                            &mut actions,
                        );
                    },
                )
            };
            let large = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 1000.));
            let label = |painted: &egui::FullOutput, text: &str| {
                painted
                    .shapes
                    .iter()
                    .find_map(|s| {
                        if let egui::Shape::Text(t) = &s.shape {
                            let rect = egui::Rect::from_min_size(t.pos, t.galley.size());
                            if t.galley.text() == text && s.clip_rect.contains_rect(rect) {
                                return Some(rect);
                            }
                        }
                        None
                    })
                    .unwrap_or_else(|| panic!("{text} clipped at {scale}x"))
            };
            // Resize a populated panel down to the small window. The
            // first paint after shrinking should already have a footer.
            for _ in 0..3 {
                let _ = draw(large, vec![]);
            }
            let painted = draw(screen, vec![]);
            assert_eq!(painted.pixels_per_point, scale);
            assert!(label(&painted, "Export…").bottom() < screen.height() - 40.);
            // egui settles the window's anchor using the previous frame's size.
            let painted = draw(screen, vec![]);
            let button = label(&painted, "Export…");
            assert!(button.bottom() < screen.height() - 40.);
            assert!(label(&painted, &size).right() < button.left());
            // Scroll past the expanded metadata options to the final row.
            let pointer = button.center() - egui::vec2(0., 100.);
            for _ in 0..4 {
                let _ = draw(
                    screen,
                    vec![
                        egui::Event::PointerMoved(pointer),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0., -500.),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            let scrolled = draw(screen, vec![]);
            assert!(label(&scrolled, "Preview").bottom() < button.top());
            assert_eq!(label(&scrolled, "Export…"), button);
            assert_eq!(label(&scrolled, &size), label(&painted, &size));
            let pos = button.center();
            for pressed in [true, false] {
                let _ = draw(
                    screen,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            assert!(
                matches!(actions.as_slice(), [PanelAction::ExportCommit]),
                "click at {scale}x"
            );
        }
    }

    fn info(main: &str, align: InfoLineAlign) -> InfoLine {
        InfoLine {
            main: main.to_owned(),
            codec: String::new(),
            is_live: false,
            is_animated: false,
            is_audio: false,
            fade: 1.0,
            align,
            progress: None,
        }
    }

    /// A folder on a dead share may be read for minutes. Its spinner turns, but doesn't keep the PC busy: egui's own had
    /// the window drawn again as soon as it was drawn (task #310, 24% of a core).
    #[test]
    fn a_folder_thats_being_read_is_drawn_15_times_a_second() {
        let row = |loading| fs_tree::Row {
            path: std::path::Path::new("/photos").into(),
            name: "photos".into(),
            depth: 0,
            expanded: true,
            loading,
            has_children: true,
            is_current: false,
            count: None,
            is_archive: false,
        };
        let wait = |loading| {
            let ctx = egui::Context::default();
            blaze_ui::install_fonts(&ctx);
            let mut wait = std::time::Duration::ZERO;
            for i in 0..5 {
                let input = egui::RawInput {
                    time: Some(i as f64),
                    ..Default::default()
                };
                let out = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        tree_row(ui, &Palette::new(true), &row(loading), &mut Vec::new());
                    });
                });
                wait = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            }
            wait
        };
        let reading = wait(true).as_millis();
        assert!((64..=67).contains(&reading), "{reading} ms");
        assert!(wait(false) > std::time::Duration::from_secs(60));
    }

    /// How [`rows_in_sight`] is called, so that the test can be tried on one that does too much.
    type LayOut = fn(&mut egui::Ui, usize, f32, &mut dyn FnMut(&mut egui::Ui, usize));

    /// What a scrolled list of `count` rows does with this layout, once it has settled: the rows that can be seen, with
    /// where they are, the height of all of it, and the most rows it was asked for in one pass.
    fn scrolled(count: usize, offset: f32, layout: LayOut) -> (Vec<(usize, f32)>, f32, usize) {
        let ctx = egui::Context::default();
        let (mut seen, mut size, mut most) = (Vec::new(), 0.0, 0);
        // Twice: the first time there's no offset yet.
        for _ in 0..2 {
            seen.clear();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let area = egui::ScrollArea::vertical()
                        .max_height(SIGHT)
                        .vertical_scroll_offset(offset);
                    let out = area.show(ui, |ui| {
                        let mut asked = 0;
                        layout(ui, count, TREE_ROW_H, &mut |ui, i| {
                            asked += 1; // whether or not anybody can see it: this is what a long list costs
                            let size = egui::vec2(100.0, TREE_ROW_H);
                            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                            if rect.intersects(ui.clip_rect()) {
                                seen.push((i, rect.top()));
                            }
                        });
                        most = most.max(asked);
                    });
                    size = out.content_size.y;
                });
            });
        }
        (seen, size, most)
    }

    const SIGHT: f32 = 300.0;
    /// As many as fit, and one that's cut off at each end.
    const FIT: usize = (SIGHT / (TREE_ROW_H + 1.0)) as usize + 2;

    fn every_row(
        ui: &mut egui::Ui,
        count: usize,
        _: f32,
        row: &mut dyn FnMut(&mut egui::Ui, usize),
    ) {
        (0..count).for_each(|i| row(ui, i));
    }

    /// Wherever it's scrolled to, the rows are where they'd be if all of them were laid out, and nobody else's are
    /// touched (task #311).
    #[test]
    fn only_the_rows_in_sight_are_laid_out() {
        let ours: LayOut = |ui, count, height, row| rows_in_sight(ui, count, height, row);
        for count in [0, 1, 5, 12, 2_000] {
            for offset in [0.0, 13.0, 26.0, 1_000.5, 51_700.0, 90_000.0] {
                let (seen, size, most) = scrolled(count, offset, ours);
                let (all, height, _) = scrolled(count, offset, every_row);
                assert_eq!((seen, size), (all, height), "{count} {offset}");
                assert!(most <= FIT, "{count} {offset}: {most} rows");
            }
        }
        // Many more than anybody would lay out.
        let (seen, _, most) = scrolled(300_000, 1_000_000.0, ours);
        assert!(!seen.is_empty() && most <= FIT, "{most} rows");
        // The count above notices a layout that goes through all of them, although nobody could see the difference.
        let (_, _, eager) = scrolled(2_000, 13.0, every_row);
        assert_eq!(eager, 2_000);
    }

    /// A `.zip`/`.7z` deck derives its tree into the core's v1 `folder_tree_panel`, not the
    /// disk-only `FsTree`. Regression for task #66: `PanelFrame::snapshot` must surface those
    /// rows as `TreeFrame::archive` — the winit skin read only `fs_tree_rows()` before, so an
    /// archive's "Folders" panel came up empty even though the tree was correctly derived.
    #[test]
    fn archive_deck_snapshots_folder_rows_not_empty() {
        use blaze_app_core::folder_tree::TreeTarget;
        use blaze_app_core::overlay::TreePanel;
        use blaze_app_core::Viewport;
        use blaze_hud::hud::TreeRow;
        use std::time::Instant;

        let mut core = AppCore::headless(Viewport {
            width: 1,
            height: 1,
            scale_factor: 1.0,
        });
        core.native_tree = true;
        core.folder_tree_open = true;
        // No displayed disk photo (an archive/empty deck): tree_is_fs() is false, so snapshot
        // must fall back to folder_tree_panel — the branch the winit skin was missing.
        assert!(core.tree_panel_visible(), "open + native → the panel shows");
        assert!(
            !core.tree_is_fs(),
            "an archive/empty deck is not the FsTree"
        );

        let mk = |depth, name: &str, current| TreeRow {
            depth,
            name: name.to_string(),
            open: false,
            current,
            marker: false,
            up: false,
            count: Some(1),
        };
        core.folder_tree_panel = Some(TreePanel {
            w: 0,
            h: 0,
            margin: 0,
            hits: Vec::new(),
            rows: vec![mk(0, "trip.7z", false), mk(1, "a", false), mk(1, "b", true)],
            targets: vec![
                Some(TreeTarget::Scope(String::new())),
                Some(TreeTarget::Scope("a".into())),
                Some(TreeTarget::Scope("b".into())),
            ],
            hovered: None,
            page: 0,
            built: Instant::now(),
        });

        let frame = PanelFrame::snapshot(&core);
        let tree = frame.tree.expect("the tree is visible");
        assert!(
            tree.rows.is_empty(),
            "an archive deck renders the archive rows, not the (empty) FsTree rows"
        );
        assert_eq!(
            tree.archive.len(),
            3,
            "all three folder rows surface (was 0 before the fix)"
        );
        assert_eq!(tree.archive[0].name, "trip.7z");
        assert_eq!(tree.archive[2].name, "b");
        assert!(tree.archive[2].current, "the current folder is marked");
        assert_eq!(
            tree.archive[1].index, 1,
            "the row index aligns with folder_tree_panel for tree_activate"
        );
        assert!(
            tree.archive.iter().all(|r| r.clickable),
            "every targeted row is clickable"
        );
    }

    /// The pure `folder_tree_panel` → [`ArchiveTreeRow`] mapping: a `…` collapse marker (no
    /// target) is inert; targeted rows are clickable and keep their panel index for activation.
    #[test]
    fn archive_tree_rows_marks_only_targeted_rows_clickable() {
        use blaze_app_core::folder_tree::TreeTarget;
        use blaze_app_core::overlay::TreePanel;
        use blaze_hud::hud::TreeRow;
        use std::time::Instant;

        let row = |depth, name: &str, marker| TreeRow {
            depth,
            name: name.to_string(),
            open: false,
            current: false,
            marker,
            up: false,
            count: None,
        };
        let panel = TreePanel {
            w: 0,
            h: 0,
            margin: 0,
            hits: Vec::new(),
            rows: vec![
                row(0, "root", false),
                row(1, "\u{2026}", true),
                row(2, "deep", false),
            ],
            targets: vec![
                Some(TreeTarget::Scope(String::new())),
                None,
                Some(TreeTarget::Scope("deep".into())),
            ],
            hovered: None,
            page: 0,
            built: Instant::now(),
        };
        let rows = archive_tree_rows(&panel);
        assert_eq!(rows.len(), 3);
        assert!(
            rows[0].clickable,
            "the root row re-scopes to the whole archive"
        );
        assert!(
            rows[1].marker && !rows[1].clickable,
            "the … marker is inert"
        );
        assert!(rows[2].clickable);
        assert_eq!(rows[2].index, 2, "index tracks position for tree_activate");
    }

    /// A core showing one PDF that failed to open with `error`.
    #[cfg(windows)]
    fn failed_pdf(error: blaze_decode::pdf::PdfError) -> AppCore {
        let mut core = AppCore::headless(blaze_app_core::Viewport {
            width: 800,
            height: 600,
            scale_factor: 1.,
        });
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(vec![PathBuf::from(
            "report.pdf",
        )]));
        core.displayed_item = Some(0);
        core.failed.insert(0);
        core.failed_reason
            .insert(0, blaze_app_core::engine::fail_reason(&error.into()));
        core
    }

    /// A song's card and waveform are part of the picture: a click goes to the canvas, which seeks.
    #[test]
    fn clicks_go_through_a_songs_card_and_waveform() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let p = Palette::new(true);
        let content = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
        let wave = waveform::tests::panel(Default::default());
        let song = SongPanel {
            card: blaze_decode::SongCard {
                format: "MP3".into(),
                title: "Song".into(),
                artist: "Artist".into(),
                rows: vec![("Format", "MP3".into())],
                ..Default::default()
            },
            height: 400.0,
            bottom: 300.0,
        };
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(content),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                waveform::waveform(ctx, &p, 230, content, &wave);
                song_card(ctx, &p, 230, content, &song);
            });
        }
        for id in ["blaze_waveform", "blaze_song_card"] {
            let place = ctx.memory(|m| m.area_rect(egui::Id::new(id))).expect(id);
            assert!(place.width() > 300.0, "{id} is drawn: {place:?}");
            // What's left is egui's own background, which the overlay never counts.
            let there = ctx.layer_id_at(place.center());
            let through = there.is_none_or(|l| l.order == egui::Order::Background);
            assert!(through, "{id}: {there:?}");
        }
    }

    /// Lay `frame` out with `events`: whether it asked for the `P` action, and where its card is.
    #[cfg(windows)]
    fn run_failure(
        ctx: &egui::Context,
        frame: &PanelFrame,
        events: Vec<egui::Event>,
    ) -> (bool, egui::Rect) {
        let mut actions = Vec::new();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800., 600.),
            )),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            build(ctx, frame, &mut actions);
        });
        let card = ctx
            .memory(|m| m.area_rect(egui::Id::new("blaze_failure_card")))
            .expect("the card painted");
        (
            actions.iter().any(|a| matches!(a, PanelAction::PlayPause)),
            card,
        )
    }

    #[cfg(windows)]
    #[test]
    fn locked_pdf_button_invokes_the_same_action_as_p() {
        let frame = PanelFrame::snapshot(&failed_pdf(blaze_decode::pdf::PdfError::Locked));
        assert_eq!(frame.failure.as_ref().unwrap().title(), "Locked PDF");
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let (_, card) = run_failure(&ctx, &frame, vec![]);
        // The button is the card's last row, 16 points from its bottom edge.
        let at = egui::pos2(card.center().x, card.bottom() - 16. - OPEN_BTN_H / 2.);
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        assert!(!run_failure(&ctx, &frame, vec![egui::Event::PointerMoved(at)]).0);
        assert!(!run_failure(&ctx, &frame, vec![click(true)]).0);
        assert!(run_failure(&ctx, &frame, vec![click(false)]).0);
    }

    /// A file that can't be shown used to leave an empty canvas. Its card names the reason, is
    /// centred whatever its height, and offers no password it can't use.
    #[cfg(windows)]
    #[test]
    fn a_file_that_cannot_be_shown_gets_a_centred_card() {
        use blaze_decode::pdf::PdfError;
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        // egui sizes a window it has never shown on an unseen first frame, then asks for another.
        let frame = PanelFrame::snapshot(&failed_pdf(PdfError::Corrupt));
        run_failure(&ctx, &frame, vec![]);
        for (error, title, can_unlock) in [
            (PdfError::Encryption, "Error Displaying Image", false),
            (PdfError::Locked, "Locked PDF", true),
            (PdfError::Corrupt, "Error Displaying Image", false),
        ] {
            let frame = PanelFrame::snapshot(&failed_pdf(error));
            let card = frame.failure.as_ref().expect("a card, not a blank canvas");
            assert_eq!(card.title(), title);
            assert_eq!(card.name, "report.pdf");
            assert_eq!(card.reason, error.to_string());
            assert_eq!(card.unlock.is_some(), can_unlock);
            let off = run_failure(&ctx, &frame, vec![]).1.center() - egui::pos2(400., 300.);
            assert!(off.length() < 2., "{error:?} card off-centre by {off:?}");
        }
    }

    /// The page and its padlock, in that order, inside the card, and nothing left of them where there's no room. A damaged PDF has neither.
    #[cfg(windows)]
    #[test]
    fn a_locked_pdf_has_its_page_with_the_padlock_on_the_corner() {
        use blaze_decode::pdf::PdfError;
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.0); // egui fades a new window in
        blaze_ui::install_fonts(&ctx);
        let (page, _, _) = pdf_page_texture(&ctx).expect("the page decodes");
        let (padlock, _, _) = padlock_texture(&ctx).expect("the padlock decodes");
        let drawn = |error: PdfError, height: f32| {
            let frame = PanelFrame::snapshot(&failed_pdf(error));
            let mut found = Vec::new();
            // The first time egui only measures.
            for _ in 0..2 {
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., height));
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let out = ctx.run(input, |ctx| {
                    build(ctx, &frame, &mut Vec::new());
                });
                found = out
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        // Without the padlock's shadow, which is the same picture in faint black.
                        egui::Shape::Rect(r)
                            if [page, padlock].contains(&r.fill_texture_id)
                                && r.fill == Color32::WHITE =>
                        {
                            Some((r.fill_texture_id, r.rect))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
            }
            let card = ctx
                .memory(|m| m.area_rect(egui::Id::new("blaze_failure_card")))
                .expect("the card painted");
            (found, card)
        };
        let (found, card) = drawn(PdfError::Locked, 600.);
        let [(first, paper), (second, lock)] = found[..] else {
            panic!("{found:?}");
        };
        assert_eq!([first, second], [page, padlock]);
        assert!(card.contains_rect(paper) && card.contains_rect(lock));
        assert!((paper.union(lock).center().x - card.center().x).abs() < 1.);
        assert!(paper.contains(lock.center()) && lock.right() > paper.right());
        assert!(lock.left() > paper.center().x && lock.top() > paper.center().y);
        assert!(drawn(PdfError::Locked, 200.).0.is_empty());
        assert!(drawn(PdfError::Corrupt, 600.).0.is_empty());
    }

    /// What stands in for the photo is whole in its first frame: not an empty card, nothing that's cut off, and nothing that gets stronger afterwards.
    #[cfg(windows)]
    #[test]
    fn the_first_frame_of_a_card_is_the_finished_one() {
        use blaze_app_core::app_core::DoorCard;
        let locked = PanelFrame::snapshot(&failed_pdf(blaze_decode::pdf::PdfError::Locked));
        let damaged = PanelFrame::snapshot(&failed_pdf(blaze_decode::pdf::PdfError::Corrupt));
        let mut archive = PanelFrame::snapshot(&failed_pdf(blaze_decode::pdf::PdfError::Corrupt));
        archive.failure = None;
        archive.door = Some(DoorCard {
            name: "Trip.zip".into(),
            format: "ZIP Archive".into(),
            shortcut: "P".into(),
            size: "1.8 GB".into(),
            contents: Default::default(),
        });
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        let time = std::cell::Cell::new(0.);
        for (what, frame) in [
            ("locked", &locked),
            ("damaged, a little smaller", &damaged),
            ("archive", &archive),
            ("locked, in the window the smaller one had", &locked),
        ] {
            let drawn = |later: f64| {
                time.set(time.get() + later);
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 600.),
                    )),
                    time: Some(time.get()),
                    ..Default::default()
                };
                let out = ctx.run(input, |ctx| {
                    build(ctx, frame, &mut Vec::new());
                });
                ctx.tessellate(out.shapes, 1.)
                    .into_iter()
                    .map(|p| match p.primitive {
                        egui::epaint::Primitive::Mesh(mesh) => Some(mesh),
                        egui::epaint::Primitive::Callback(_) => None, // the card's own background
                    })
                    .collect::<Vec<_>>()
            };
            let first = drawn(0.01);
            assert!(first.len() > 4, "{what}: an empty card");
            assert!(first == drawn(10.), "{what}: it changes afterwards");
        }
    }

    /// Lay out just the info line in one egui frame at a fixed screen size.
    fn run_info(ctx: &egui::Context, screen: egui::Rect, line: &InfoLine) {
        let p = Palette::new(true);
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            info_line(ctx, &p, 255, ctx.screen_rect(), line, &mut Vec::new())
        });
    }

    #[test]
    fn playback_controls_leave_room_for_both_sides_at_small_widths() {
        for width in [260., 280., 320., 430., 560., 620.] {
            let layout = PlaybackLayout::new(width);
            assert!(layout.side >= 48.);
            assert!(layout.volume_width + 24. <= layout.side);
            assert!(layout.item_offset + 14. <= width / 2. - layout.side);
            assert!(layout.item_offset - layout.chapter_offset >= 24.);
            assert!(layout.chapter_offset >= 26.);
        }
        assert!(PlaybackLayout::new(430.).volume_width > 60.);
    }

    #[test]
    fn chapters_and_long_titles_never_move_the_scrubber() {
        let ctx = egui::Context::default();
        let mut line = info("clip.mp4", InfoLineAlign::Center);
        let screen = |w| egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, 500.));
        line.progress = Some(InfoProgress {
            session: 1,
            level: 100,
            speed: 1.,
            multiple: true,
            titles: false,
            subtitles: false,
            picker: None,
            song: false,
            song_words: false,
            held: None,
            elapsed: "0:00".into(),
            total: Some("1:00".into()),
            fraction: 0.,
            show_pause: false,
            playing: false,
            chapters: None,
        });
        run_info(&ctx, screen(900.), &line);
        let baseline = info_rect(&ctx).width();
        let marks = [(0, "Opening"), (30, "The long way home")].map(|(s, title)| {
            blaze_decode::chapters::Chapter::new(std::time::Duration::from_secs(s), title)
        });
        line.progress.as_mut().unwrap().chapters = Some(ChapterBar {
            marks: marks.into(),
            duration: std::time::Duration::from_secs(60),
            previous: false,
            next: true,
        });
        // The preview stays over Play, even near the ends of the timeline
        // and when the chapter title changes width.
        run_info(&ctx, screen(900.), &line);
        let pill = info_rect(&ctx);
        for (x, title) in [
            (pill.left() + 80., "Opening"),
            (pill.right() - 80., "The long way home"),
        ] {
            let input = egui::RawInput {
                screen_rect: Some(screen(900.)),
                events: vec![egui::Event::PointerMoved(egui::pos2(
                    x,
                    pill.bottom() - INFO_INSET - 7.,
                ))],
                ..Default::default()
            };
            let frame = ctx.run(input, |ctx| {
                info_line(
                    ctx,
                    &Palette::new(true),
                    255,
                    ctx.screen_rect(),
                    &line,
                    &mut Vec::new(),
                )
            });
            let preview = frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text().starts_with(title) => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    _ => None,
                })
                .expect("chapter and time at the hovered position");
            assert!(preview.bottom() < pill.top());
            assert!(
                (preview.center().x - pill.center().x).abs() <= 1.,
                "{preview:?} over {pill:?}"
            );
        }
        line.progress.as_mut().unwrap().held = Some(true);
        line.main = "a-very-long-title-".repeat(32);
        run_info(&ctx, screen(900.), &line);
        assert_eq!(info_rect(&ctx).width(), baseline);
        run_info(&ctx, screen(340.), &line);
        assert_eq!(info_rect(&ctx).width(), 340. - 2. * EDGE);
    }

    #[test]
    fn the_movie_bar_is_never_lighter_than_88_percent() {
        for dark in [true, false] {
            let sixty = opacity_to_alpha(60, dark);
            assert_eq!(info_alpha(sixty, true, dark), opacity_to_alpha(88, dark));
            assert_eq!(
                info_alpha(sixty, false, dark),
                sixty,
                "the plain info line keeps the setting"
            );
            assert_eq!(
                info_alpha(255, true, dark),
                255,
                "a more opaque setting still wins"
            );
        }
    }

    /// Every kind of text in the panels has the contrast small text needs (4.5:1), over a photo that's
    /// white, black or anything between, blended as the renderer does it: in linear light (#325).
    #[test]
    fn text_in_the_panels_can_be_read_over_any_photo() {
        let opacity = blaze_app_core::settings::Settings::default().panel_opacity;
        for dark in [true, false] {
            let p = panel_palette(dark);
            let alpha = opacity_to_alpha(opacity, dark);
            let bar = info_alpha(0, true, dark);
            // The third kind, the names of rows, is in the panels only.
            let texts = [p.text, p.text_secondary, panel_secondary(&p)];
            for (what, base, alpha, texts) in [
                ("panel", panel_surface(&p), alpha, &texts[..]),
                ("playback bar", panel_surface(&p), bar, &texts[..2]),
                ("toolbar", p.page, alpha, &texts[..2]),
            ] {
                let fill = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha);
                for photo in 0..=255 {
                    let seen = egui::Rgba::from(fill)
                        + egui::Rgba::from(Color32::from_gray(photo))
                            * (1.0 - f32::from(alpha) / 255.0);
                    for &text in texts {
                        let (a, b) = (egui::Rgba::from(text).g() + 0.05, seen.g() + 0.05);
                        let contrast = a.max(b) / a.min(b);
                        assert!(
                            contrast >= 4.5,
                            "{what}, dark {dark}, over {photo}: {text:?} has {contrast}"
                        );
                    }
                }
            }
        }
    }

    /// The number in Settings is what a dark panel looks like over white, and both ends are what they say.
    #[test]
    fn a_panel_is_as_solid_as_its_number() {
        for dark in [true, false] {
            assert_eq!(opacity_to_alpha(100, dark), 255);
            assert_eq!(opacity_to_alpha(0, dark), 0);
            let alphas: Vec<u8> = (0..=100).map(|o| opacity_to_alpha(o, dark)).collect();
            assert!(alphas.is_sorted());
        }
        // 50% of gray 51 over white, mixed the ordinary way: (51 + 255) / 2.
        let alpha = f32::from(opacity_to_alpha(50, true)) / 255.0;
        let surface = egui::Rgba::from(panel_surface_of(true)).r();
        let seen = egui::ecolor::gamma_u8_from_linear_f32(surface * alpha + 1.0 - alpha);
        assert!((152..=154).contains(&seen), "{seen}");
    }

    #[test]
    fn a_track_picker_stays_open_while_the_window_has_focus() {
        // egui-winit's input starts unfocused and the shell never forwarded focus, so the
        // picker closed on its first frame and the bar could not be held on Windows.
        let picker = MoviePicker {
            session: 7,
            deck: 0,
            kind: PickerKind::Subtitles,
            extras: None,
            known: true,
            rows: vec![blaze_app_core::tracks::PickerRow {
                label: "English".into(),
                active: true,
            }]
            .into(),
        };
        for focused in [true, false] {
            let progress = InfoProgress {
                session: 7,
                level: 100,
                speed: 1.,
                multiple: false,
                titles: false,
                subtitles: true,
                picker: Some(picker.clone()),
                song: false,
                song_words: false,
                chapters: None,
                held: Some(true),
                elapsed: "0:04".into(),
                total: Some("0:24".into()),
                fraction: 0.2,
                show_pause: false,
                playing: false,
            };
            let ctx = egui::Context::default();
            let winit_input = egui::RawInput {
                focused: false,
                ..Default::default()
            };
            let mut actions = vec![];
            let mut held = false;
            let _ = ctx.run(
                crate::egui_overlay::frame_input(winit_input, focused),
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let rect =
                            egui::Rect::from_min_size(egui::pos2(10., 300.), egui::vec2(560., 78.));
                        held = playback::controls(
                            ui,
                            &Palette::new(true),
                            rect,
                            322.,
                            &progress,
                            &mut actions,
                        );
                    });
                },
            );
            let closed = actions
                .iter()
                .any(|a| matches!(a, PanelAction::MoviePicker(None)));
            assert_eq!(closed, !focused, "focused={focused}");
            assert!(held, "an open picker holds the bar");
        }
    }

    #[test]
    fn scrub_controls_show_the_intended_action_while_the_clock_is_held() {
        // Both seeks have a stopped clock. Only the playing one offers Pause.
        for show_pause in [false, true] {
            let progress = InfoProgress {
                session: 7,
                level: 100,
                speed: 1.,
                multiple: false,
                titles: false,
                subtitles: false,
                picker: None,
                song: false,
                song_words: false,
                chapters: None,
                held: Some(true),
                elapsed: "0:04".into(),
                total: Some("0:24".into()),
                fraction: 1. / 6.,
                show_pause,
                playing: false,
            };
            let ctx = egui::Context::default();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect =
                        egui::Rect::from_min_size(egui::pos2(10., 20.), egui::vec2(560., 78.));
                    playback::controls(
                        ui,
                        &Palette::new(true),
                        rect,
                        42.,
                        &progress,
                        &mut Vec::new(),
                    );
                    for (icon, expected) in [(Icon::Pause, show_pause), (Icon::Play, !show_pause)] {
                        assert_eq!(ctx.read_response(ui.id().with(icon)).is_some(), expected);
                    }
                });
            });
        }
    }

    #[test]
    fn scrub_preview_only_during_motion_and_release_is_never_throttled() {
        let width = 900.;
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 500.));
        let mut line = info("film.mkv", InfoLineAlign::Center);
        line.progress = Some(InfoProgress {
            session: 7,
            level: 70,
            speed: 1.,
            multiple: true,
            titles: false,
            subtitles: true,
            picker: None,
            song: false,
            song_words: false,
            chapters: Some(ChapterBar::sample()),
            elapsed: "0:42".into(),
            total: Some("9:01".into()),
            fraction: 0.1,
            show_pause: false,
            playing: false,
            held: None,
        });
        // The Area's first pass measures the invisible content. Paint the
        // visible frame whose hit regions egui will use for the press.
        run_info(&ctx, screen, &line);
        run_info(&ctx, screen, &line);
        let bar = info_rect(&ctx);
        let pointer = |time, dx, pressed: Option<bool>| {
            let pos = egui::pos2(bar.center().x + dx, bar.bottom() - INFO_INSET - 8.);
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if let Some(pressed) = pressed {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::default(),
                });
            }
            let mut actions = vec![];
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    info_line(
                        ctx,
                        &Palette::new(true),
                        255,
                        ctx.screen_rect(),
                        &line,
                        &mut actions,
                    )
                },
            );
            actions.into_iter().find_map(|a| match a {
                PanelAction::SeekVideo { dragging, held, .. } => Some((dragging, held)),
                _ => None,
            })
        };
        // (preview, held): the press is precise but already holds the audio.
        assert_eq!(pointer(1., 0., Some(true)), Some((false, true)));
        assert_eq!(pointer(1.07, 50., None), Some((true, true)));
        assert_eq!(pointer(1.08, 80., None), None);
        assert_eq!(pointer(1.09, 90., Some(false)), Some((false, false)));
    }

    /// What a screen reader finds in the playback bar (Armin, task #427): each control by name, where they were "Custom"
    /// and a nameless slider.
    #[test]
    fn a_screen_reader_hears_the_playback_bar() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 500.));
        let mut line = info("film.mkv", InfoLineAlign::Center);
        line.progress = Some(InfoProgress {
            session: 7,
            level: 70,
            speed: 1.,
            multiple: false,
            titles: false,
            subtitles: false,
            picker: None,
            song: false,
            song_words: false,
            chapters: None,
            elapsed: "0:42".into(),
            total: Some("9:01".into()),
            fraction: 0.1,
            show_pause: false,
            playing: false,
            held: None,
        });
        let mut update = None;
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                info_line(
                    ctx,
                    &Palette::new(true),
                    255,
                    ctx.screen_rect(),
                    &line,
                    &mut Vec::new(),
                )
            });
            update = out.platform_output.accesskit_update.or(update);
        }
        let nodes = update.expect("a tree").nodes;
        let named = |name: &str| {
            nodes
                .iter()
                .find(|(_, n)| n.name() == Some(name))
                .map(|(_, n)| n.clone())
        };
        for name in [
            "Play",
            "Mute",
            "Play slower",
            "Play faster",
            "Playback speed 1×",
        ] {
            assert_eq!(
                named(name).map(|n| n.role()),
                Some(egui::accesskit::Role::Button),
                "{name}"
            );
        }
        assert!(named("Volume").is_some(), "the volume");
        let time = named("Time").expect("the time bar");
        assert_eq!(time.role(), egui::accesskit::Role::Slider);
        assert_eq!(time.value(), Some("0:42 of 9:01"));
    }

    #[test]
    fn playback_clicks_dispatch_to_the_right_controls_at_both_widths() {
        for width in [320., 900.] {
            let ctx = egui::Context::default();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 500.));
            let mut line = info("film.mkv", InfoLineAlign::Center);
            line.progress = Some(InfoProgress {
                session: 7,
                level: 70,
                speed: 1.,
                multiple: true,
                titles: true,
                subtitles: true,
                picker: None,
                song: false,
                song_words: false,
                chapters: Some(ChapterBar::sample()),
                elapsed: "0:42".into(),
                total: Some("9:01".into()),
                fraction: 0.1,
                show_pause: false,
                playing: false,
                held: None,
            });
            // The Area's first pass measures the invisible content. Paint the
            // visible frame whose hit regions egui will use for the press.
            run_info(&ctx, screen, &line);
            run_info(&ctx, screen, &line);
            let bar = info_rect(&ctx);
            let layout = PlaybackLayout::new(bar.width() - 2. * INFO_PAD);
            let click = |x| {
                let pos = egui::pos2(x, bar.center().y);
                let mut actions = vec![];
                for pressed in [true, false] {
                    let raw = egui::RawInput {
                        screen_rect: Some(screen),
                        events: vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    };
                    let _ = ctx.run(raw, |ctx| {
                        info_line(
                            ctx,
                            &Palette::new(true),
                            255,
                            ctx.screen_rect(),
                            &line,
                            &mut actions,
                        )
                    });
                }
                actions
            };
            for (x, action) in [
                (bar.left() + INFO_PAD + 12., Action::MuteLiveAudio),
                (bar.center().x - layout.item_offset, Action::Prev),
                (bar.center().x - layout.chapter_offset, Action::ChapterPrev),
                (bar.center().x, Action::PlayPause),
                (bar.center().x + layout.chapter_offset, Action::ChapterNext),
                (bar.center().x + layout.item_offset, Action::SkipNext),
            ] {
                assert!(
                    matches!(click(x).as_slice(),[PanelAction::DispatchAction(a)] if *a==action),
                    "width {width}, {action:?}"
                );
            }
            for (offset, kind) in [
                (36., PickerKind::Audio),
                (12., PickerKind::Subtitles),
                (60., PickerKind::Titles),
            ] {
                if kind == PickerKind::Titles && layout.side < 78. {
                    continue;
                }
                assert!(
                    matches!(click(bar.right()-INFO_PAD-offset).as_slice(),[PanelAction::MoviePicker(Some((7,a)))] if *a==kind),
                    "picker {kind:?} at width {width}"
                );
            }
            if layout.volume_width >= 32. {
                assert!(
                    click(bar.left() + INFO_PAD + 28. + layout.volume_width / 2.)
                        .iter()
                        .any(|a| matches!(a, PanelAction::MovieLevel(40..=60)))
                );
            }
        }
    }

    /// Task #201: arrows step, the number opens the list, and a double-click goes back to 1x.
    #[test]
    fn the_speed_has_arrows_a_list_and_a_way_back() {
        for (width, song, arrows) in [
            (900., false, true),
            (900., true, true),
            (420., false, false),
        ] {
            let ctx = egui::Context::default();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 500.));
            let mut line = info("film.mkv", InfoLineAlign::Center);
            line.progress = Some(InfoProgress {
                session: 7,
                level: 70,
                speed: 1.5,
                multiple: true,
                titles: false,
                subtitles: false,
                picker: None,
                song,
                song_words: false,
                chapters: None,
                elapsed: "0:42".into(),
                total: Some("9:01".into()),
                fraction: 0.1,
                show_pause: false,
                playing: false,
                held: None,
            });
            run_info(&ctx, screen, &line);
            run_info(&ctx, screen, &line);
            let bar = info_rect(&ctx);
            let mut time = 10.;
            let mut click = |x: f32, times: usize| {
                let pos = egui::pos2(x, bar.center().y);
                let mut actions = vec![];
                time += 5.;
                for pressed in [true, false].repeat(times) {
                    time += 0.03;
                    let raw = egui::RawInput {
                        screen_rect: Some(screen),
                        time: Some(time),
                        events: vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    };
                    let _ = ctx.run(raw, |ctx| {
                        info_line(
                            ctx,
                            &Palette::new(true),
                            255,
                            ctx.screen_rect(),
                            &line,
                            &mut actions,
                        )
                    });
                }
                actions
            };
            let end = bar.right() - INFO_PAD - if song { 0. } else { 52. };
            let number = end - 20. - if arrows { 24. } else { 0. };
            let opens = |a: &PanelAction| {
                matches!(a, PanelAction::MoviePicker(Some((7, PickerKind::Speed))))
            };
            assert!(click(number, 1).iter().any(opens), "width {width}");
            let twice = click(number, 2);
            let normal =
                |a: &PanelAction| matches!(a, PanelAction::DispatchAction(Action::SpeedNormal));
            assert!(opens(&twice[0]), "at once");
            assert!(normal(twice.last().unwrap()));
            for (x, action) in [
                (number - 32., Action::SpeedSlower),
                (number + 32., Action::SpeedFaster),
            ] {
                let stepped = click(x, 1);
                let stepped = stepped
                    .iter()
                    .any(|a| matches!(a, PanelAction::DispatchAction(a) if *a == action));
                assert_eq!(stepped, arrows, "{action:?} at {width}");
            }
        }
    }

    #[test]
    fn playback_bar_holds_only_the_transient_line_under_the_pointer() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0));
        let mut line = info("video.mkv", InfoLineAlign::Center);
        line.progress = Some(InfoProgress {
            session: 1,
            level: 100,
            speed: 1.,
            multiple: true,
            titles: false,
            subtitles: false,
            picker: None,
            song: false,
            song_words: false,
            chapters: None,
            elapsed: "0:10".into(),
            total: Some("9:40".into()),
            fraction: 0.02,
            show_pause: false,
            playing: false,
            held: Some(false),
        });
        run_info(&ctx, screen, &line);
        let bar = info_rect(&ctx);
        let interact = |line: &InfoLine, focused, events| {
            let mut actions = vec![];
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                focused,
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                info_line(
                    ctx,
                    &Palette::new(true),
                    255,
                    ctx.screen_rect(),
                    line,
                    &mut actions,
                )
            });
            actions.into_iter().find_map(|action| match action {
                PanelAction::VideoControlsHeld(held) => Some(held),
                _ => None,
            })
        };
        let hover =
            |line: &InfoLine, pos| interact(line, true, vec![egui::Event::PointerMoved(pos)]);
        let play = bar.center();
        let outside = bar.left_bottom() + egui::vec2(-10.0, -14.0);
        assert_eq!(hover(&line, outside), None);
        assert_eq!(hover(&line, play), Some(true));
        line.progress.as_mut().unwrap().held = Some(true);
        assert_eq!(hover(&line, bar.center()), None);
        assert_eq!(hover(&line, outside), Some(false));
        let track = egui::pos2(bar.center().x, bar.bottom() - 14.);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        assert_eq!(
            interact(
                &line,
                true,
                vec![egui::Event::PointerMoved(track), button(track, true)]
            ),
            None
        );
        assert_eq!(hover(&line, outside), None, "drag capture keeps the bar up");
        assert_eq!(
            interact(&line, true, vec![button(outside, false)]),
            Some(false)
        );
        assert_eq!(
            interact(&line, false, vec![egui::Event::PointerMoved(play)]),
            Some(false)
        );
        line.progress.as_mut().unwrap().held = None;
        assert_eq!(hover(&line, play), None);
    }

    fn info_rect(ctx: &egui::Context) -> egui::Rect {
        egui::AreaState::load(ctx, egui::Id::new("blaze_info_line"))
            .expect("info-line area laid out")
            .rect()
    }

    /// Regression: a right-aligned info line must pin to the right edge on every photo,
    /// independent of the *previous* photo's width. egui's default `Area` re-clamps the area to
    /// the screen using the previous frame's stored size, so before `constrain(false)` a photo
    /// whose line was narrower than the last got shoved left — the "bounce". (Center was immune
    /// since it never sits near an edge, which is the asymmetry the fix targets.) The overlay is
    /// retained, so a photo change is a *single* frame — reproduced here as one narrow frame after
    /// settling on a wide one. Without the fix the narrow line's right edge lands ~377px inboard.
    #[test]
    fn right_aligned_info_line_pins_to_edge_regardless_of_previous_width() {
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(2000.0, 1000.0));
        let want_right = screen.right() - EDGE;

        // Settle on a wide line (egui's first frame for an area is a sizing pass).
        let wide = info(
            "2001-a-very-long-folder/a-long-name.heic \u{b7} 8192 \u{d7} 6144 extra width",
            InfoLineAlign::Right,
        );
        run_info(&ctx, screen, &wide);
        run_info(&ctx, screen, &wide);
        assert!(
            (info_rect(&ctx).right() - want_right).abs() < 2.0,
            "wide line should already sit flush at the right edge"
        );

        // One narrow frame — exactly what a photo change does. Its right edge must stay flush,
        // not shift left by the wide->narrow width delta.
        run_info(&ctx, screen, &info("x", InfoLineAlign::Right));
        let got = info_rect(&ctx).right();
        assert!(
            (got - want_right).abs() < 2.0,
            "narrow line bounced: right edge {got}, expected {want_right}"
        );
    }

    /// **Regression: this deadlocked the app.** The door artwork's texture cache called
    /// `ctx.load_texture` from inside `ctx.data_mut`, which re-enters the Context's
    /// non-reentrant lock — so the event loop froze the instant the first door rendered
    /// (owner: "the app freezes and effectively crashes"). Every existing door test was
    /// core-side with no egui context, so nothing caught it.
    ///
    /// A revival hangs rather than fails, which is ugly but unmissable — and far better
    /// than shipping the freeze again.
    #[test]
    fn door_art_texture_does_not_deadlock_the_context() {
        let ctx = egui::Context::default();
        // First call: decodes + uploads. Second: must hit the cache, not re-upload.
        let a = door_art_texture(&ctx).expect("the artwork decodes and uploads");
        let b = door_art_texture(&ctx).expect("cached");
        assert_eq!(a.0, b.0, "one texture, cached in the ctx");
        // Identify it by what it is, not a size that moves with the asset or the crop.
        let art = blaze_app_core::engine::door_artwork().expect("artwork decodes");
        assert_eq!((a.1, a.2), (art.width, art.height));
    }

    /// **Regression: the card centred itself using the *previous* door's width.**
    ///
    /// `sdf_panel`'s Window is auto-sized, and an anchored auto-sized Window is placed from
    /// the rect egui cached on its last run. Every other panel has a constant width so it
    /// settles once and never drifts; this card's width follows the filename, so each size
    /// change centred with the stale one — and since the retained overlay only rebuilds when
    /// the shell dirties it, egui's settle frame never arrived. A long name was off-centre,
    /// the next door was off-centre too, the third was fine (owner, 2026-07-17).
    ///
    /// Simulates that exactly: build a narrow card and a wide one **in the same context**,
    /// back to back, and require each to be centred on its own first frame. Against the old
    /// `CENTER_CENTER` anchoring the second assert fails, because the wide card is placed
    /// with the narrow one's width.
    #[test]
    fn a_door_card_centres_on_its_first_frame_at_any_width() {
        let ctx = egui::Context::default();
        blaze_ui::install_fonts(&ctx);

        let card_rect = |name: &str| -> egui::Rect {
            let card = blaze_app_core::app_core::DoorCard {
                name: name.to_string(),
                format: "ZIP Archive".into(),
                shortcut: "P".into(),
                size: "1.8 GB".into(),
                contents: Default::default(),
            };
            let mut actions = Vec::new();
            let _ = ctx.run(Default::default(), |ctx| {
                let p = Palette::new(true);
                door_card(ctx, &p, 242, ctx.screen_rect(), &card, &mut actions);
            });
            // The window's own rect. Deliberately **not** a shape's clip rect: the SDF
            // shadow paints into an expanded, deliberately off-centre clip, so reading that
            // reports a centred card as 62 px out — which cost me a while.
            ctx.memory(|m| m.area_rect(egui::Id::new("blaze_door_card")))
                .expect("the card painted")
        };

        let screen_cx = ctx.screen_rect().center().x;
        let narrow = card_rect("a.zip");
        assert!(
            (narrow.center().x - screen_cx).abs() < 2.0,
            "narrow card off-centre by {}",
            narrow.center().x - screen_cx
        );

        // The size changes here. This is the frame that used to be wrong.
        let wide = card_rect("a-really-quite-unreasonably-long-archive-name-2019.tar.zst");
        assert!(
            wide.width() > narrow.width(),
            "the long name should widen the card ({} vs {})",
            wide.width(),
            narrow.width()
        );
        assert!(
            (wide.center().x - screen_cx).abs() < 2.0,
            "wide card off-centre by {} — placed with the previous card's width",
            wide.center().x - screen_cx
        );
    }
}

#[cfg(test)]
mod access_tests {
    use super::{icon_hit, named_tab};
    use egui::accesskit::Role;

    /// What a screen reader finds of the panels' icons and tabs (task #416): a named button for an icon, and a tab with its
    /// name and whether it's shown. They were nameless before.
    #[test]
    fn panel_icons_and_tabs_have_names() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut update = None;
        for _ in 0..2 {
            let out = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect =
                        egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(20.0, 20.0));
                    let _ = icon_hit(ui, rect, "hdr_close", "Close");
                    let tab =
                        egui::Rect::from_min_size(egui::pos2(40.0, 10.0), egui::vec2(60.0, 20.0));
                    let resp = ui.interact(tab, ui.id().with("tab"), egui::Sense::click());
                    named_tab(ui, &resp, "Details", true);
                });
            });
            update = out.platform_output.accesskit_update.or(update);
        }
        let nodes = update.expect("a tree").nodes;
        let find = |role: Role, name: &str| {
            nodes
                .iter()
                .find(|(_, n)| n.role() == role && n.name() == Some(name))
        };
        assert!(
            find(Role::Button, "Close").is_some(),
            "the icon is a button named Close"
        );
        let (_, tab) = find(Role::Tab, "Details").expect("a tab named Details");
        assert_eq!(tab.is_selected(), Some(true));
    }
}

#[cfg(test)]
mod settle_tests {
    use super::sdf_panel;
    use egui::{Align2, Margin};

    /// A frame of a panel with `content_h` of contents, in a window `screen` large, as the overlay draws one: whether egui
    /// asked for another frame at once.
    fn frame(ctx: &egui::Context, screen: egui::Vec2, content_h: f32) -> bool {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| {
            let p = super::panel_palette(true);
            sdf_panel(
                ctx,
                &p,
                255,
                "settle_card",
                Align2::LEFT_TOP,
                egui::vec2(10.0, 10.0),
                (screen.y - 20.0).max(40.0),
                12.0,
                Margin::same(8.0),
                1.0,
                |ui| {
                    ui.allocate_exact_size(egui::vec2(200.0, content_h), egui::Sense::hover());
                },
            );
        });
        out.viewport_output
            .values()
            .any(|v| v.repaint_delay.is_zero())
    }

    /// Armin's card: a short one, then a tall one in the next frame. The first frame of the tall one still has the short
    /// one's size and is cut off, so another frame is asked for; once the window has taken its size, none is.
    #[test]
    fn a_panel_asks_for_one_more_frame_after_it_grows_and_then_stops() {
        let ctx = egui::Context::default();
        // Long enough for egui's own first frames, and for its window to take the short card's size.
        for _ in 0..10 {
            frame(&ctx, egui::vec2(800.0, 800.0), 150.0);
        }
        assert!(!frame(&ctx, egui::vec2(800.0, 800.0), 150.0), "settled");
        assert!(
            frame(&ctx, egui::vec2(800.0, 800.0), 700.0),
            "the window still had the short card's size: one more frame"
        );
        let more: Vec<bool> = (0..6)
            .map(|_| frame(&ctx, egui::vec2(800.0, 800.0), 700.0))
            .collect();
        assert!(
            !more[2..].iter().any(|&a| a),
            "it settled, and stopped asking: {more:?}"
        );
    }

    /// A panel whose contents change size every frame never settles: it asks a few times and then stops, so the app
    /// doesn't draw for ever (Rowan).
    #[test]
    fn a_panel_that_never_settles_stops_asking() {
        let ctx = egui::Context::default();
        let asked: Vec<bool> = (0..30)
            .map(|i| frame(&ctx, egui::vec2(800.0, 800.0), 100.0 + 20.0 * i as f32))
            .collect();
        assert!(
            asked[15..].iter().any(|&a| a),
            "it asked once it was cut off: {asked:?}"
        );
        assert!(!asked[24..].iter().any(|&a| a), "and stopped: {asked:?}");
    }

    /// A panel taller than its room stays cut off: it asks a few times and then no more.
    #[test]
    fn a_panel_taller_than_its_room_stops_asking() {
        let ctx = egui::Context::default();
        for _ in 0..10 {
            frame(&ctx, egui::vec2(800.0, 300.0), 900.0);
        }
        let later: Vec<bool> = (0..5)
            .map(|_| frame(&ctx, egui::vec2(800.0, 300.0), 900.0))
            .collect();
        assert!(!later.iter().any(|&a| a), "{later:?}");
    }
}
