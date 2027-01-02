import AppKit
import Carbon.HIToolbox
import AVFoundation
import Observation
import BlazeMacFfi
import BlazeSong
import BlazePDFText
import QuartzCore
import SwiftUI
import UniformTypeIdentifiers

/// Which NS2 dialog is presented as a SwiftUI sheet over the canvas. Confirm/Message are
/// NSAlert sheets (native buttons + Return/Esc for free); About is the standard NSApp
/// panel; Settings is its own window — none of those ride through here.
enum SheetKind: String, Identifiable {
    case password, ask, page, date, album, albumName, loading, scanning, fileName, server
    var id: String { rawValue }
}

/// The Swift-side owner of the Rust engine — the NS1 host model.
///
/// Owns the opaque `AppCoreHandle` (the whole `AppCore` lives behind it), forwards input
/// events in, and pulls the effect queue dry on the main actor after every event/tick —
/// the FFI main-thread rule: a worker thread may only *schedule* a drain, never run one.
@MainActor
@Observable
final class CoreModel {
    /// The Rust engine. All calls happen on the main actor.
    private let core: AppCoreHandle
    /// Renaming many files at once (task #369).
    @ObservationIgnored private(set) lazy var rename = RenameModel(core: core) { [weak self] in
        self?.kick()
        self?.drainEffects()
    }
    /// For tests: made-up places, so that nobody asks the Mac for its own, and nothing is kept for the next start.
    @ObservationIgnored private let testPlaces: BrowsePlaces?
    /// The file browser beside the photo, a trial behind a switch (task #260).
    @ObservationIgnored private(set) lazy var browse: BrowseModel = {
        let browse = BrowseModel(core: core, places: testPlaces ?? BrowsePlaces(), kept: testPlaces == nil ? .standard : nil) { [weak self] in
            self?.kick()
            self?.drainEffects()
        }
        browse.connectToServer = { [weak self] in self?.connectToServer($0) }
        browse.willShow = { [weak self] shown in
            // From before it comes until after it has gone, only the canvas's left edge moves.
            if shown { self?.canvasView?.staysAtTheRight = true }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
                guard let self else { return }
                self.canvasView?.staysAtTheRight = self.browse.state.visible
            }
        }
        return browse
    }()
    let pdfText = PDFTextInteraction()
    @ObservationIgnored private var pdfVisibility = PageTextVisibility()

    // MARK: - Dialog state (NS2) — the SwiftUI-observable model the drain mutates

    /// The presented sheet, driven by ShowDialog/CloseDialog. Set programmatically here;
    /// a *user* dismissal goes through `userDismissedSheet()` (→ `dialog_dismissed`).
    private(set) var activeSheet: SheetKind?
    @ObservationIgnored private(set) lazy var server = ServerConnector()
    private(set) var pageCount = 0
    /// The deck a page or a date was asked for.
    private var pageDeck: UInt64 = 0
    /// The years there are photos from (task #267).
    private(set) var datesHere = ""
    /// The list of albums that's up: what it offers, for how many photos, and for which number key.
    private(set) var albumChoices: [AlbumChoiceRow] = []
    private(set) var choosingCount = 0
    private(set) var choosingKey = ""
    /// Settings shows the albums of the keys, and something about them may have changed.
    var watchesAlbumKeys = false
    private(set) var albumKeyNews = 0
    /// Goes up when the Folders panel has changed which folder a key sorts into.
    private(set) var folderKeyNews = 0

    /// What a date someone is typing means, or empty.
    func dateMeant(_ text: String) -> String { core.date_meant(text).toString() }

    /// The File menu is about to open, or the library or its album is another one.
    func syncAlbumCommands() {
        menuBar?.syncAlbums(
            change: canChangeLibrary, remove: canRemoveFromAlbum,
            favorite: canChangeLibrary && core.is_favorite_here(), selected: selectedCount,
            allFavorites: selectedAreFavorites,
            sort: core.sort_selected_title(false).toString())
    }

    /// The command for the selected photos takes them out of the favorites.
    var selectedAreFavorites: Bool { canChangeLibrary && core.selected_are_favorites() }

    /// What the toolbar's Delete button does here.
    var deleteTitle: String {
        canChangeLibrary ? core.library_delete_title(0).toString() : "Delete"
    }

    // MARK: The list of albums (task #258)

    var albumSheetTitle: String { Self.albumSheetTitle(count: choosingCount, key: choosingKey) }

    /// "Add 12 Photos to Album", or what the sheet is called when it's for a number key.
    nonisolated static func albumSheetTitle(count: Int, key: String) -> String {
        let photos = count == 1 ? "" : " \(count.formatted()) Photos"
        return key.isEmpty ? "Add\(photos) to Album" : "Album for the Key"
    }

    /// Only a key that has no album yet needs a word about what happens.
    var albumSheetNote: String { Self.albumSheetNote(count: choosingCount, key: choosingKey) }

    nonisolated static func albumSheetNote(count: Int, key: String) -> String {
        guard !key.isEmpty else { return "" }
        let now = count == 1 ? "This photo is" : "\(count.formatted()) photos are"
        return "\(now) added now. From then on, \(key) adds to that album."
    }

    /// The albums photos can go into. Empty when no library is open that can be changed.
    func readAlbumChoices() -> [AlbumChoiceRow] {
        (0..<Int(core.read_album_choices())).map { i in
            let read = { (what: UInt8) in self.core.album_choice(UInt(i), what).toString() }
            return AlbumChoiceRow(id: read(0), title: read(1), inside: read(2), key: read(3))
        }
    }

    /// One number key in Settings > Quick Sort > Photos Library.
    struct AlbumSlotItem: Identifiable {
        let index: Int
        let chord: String
        /// It has an album. Its name is empty while the library isn't open.
        let taken: Bool
        let title: String
        var id: Int { index }
    }

    /// Settings has a tab for the albums (task #258).
    var libraryChangesOffered: Bool { core.library_changes_offered() }

    func albumSlots() -> [AlbumSlotItem] {
        (0..<Int(quick_sort_slot_count())).map { i in
            AlbumSlotItem(
                index: i, chord: core.quick_sort_slot_chord(UInt(i)).toString(),
                taken: core.album_slot_taken(UInt(i)),
                title: core.album_slot_title(UInt(i)).toString())
        }
    }

    /// `album` is its id. Empty = none.
    func setAlbumSlot(_ slot: Int, _ album: String) {
        core.set_album_slot(UInt(slot), album)
    }

    /// An empty album, for that key.
    func newAlbum(forKey slot: Int, _ title: String) {
        core.new_album_for_key(UInt(slot), title)
        kick()
        drainEffects()
    }

    func clearAlbumSlots() {
        core.clear_album_slots()
    }

    func chooseAlbum(_ id: String) {
        core.album_chosen(id)
        kick()
        drainEffects()
    }

    func nameAlbum(_ title: String) {
        core.new_album_named(title)
        kick()
        drainEffects()
    }

    /// The window for renaming many files, while there is one.
    @ObservationIgnored private var renamePanel: RenamePanel?

    var fileCommands: [MenuBar.FileCommand] { MenuBar.FileCommand.all(core.file_commands().toString()) }

    /// The name of the file on screen that gets another one.
    private(set) var fileToName = ""

    /// Why it can't be this one, or nil: then it's done, and the sheet goes.
    func nameFile(_ name: String) -> String? {
        let trouble = core.name_file(name).toString()
        kick()
        drainEffects()
        return trouble.isEmpty ? nil : trouble
    }

    /// The album that gets another name. Empty = the name is for a new one.
    private(set) var renaming = ""

    /// Ask for it: "" = for a new album.
    func askForAlbumName(_ album: String = "") {
        core.name_album(album)
        kick()
        drainEffects()
    }

    func albumNamed(_ title: String) {
        core.album_named(title)
        kick()
        drainEffects()
    }

    func closeAlbumSheet() {
        core.dialog_dismissed()
        drainEffects()
    }

    func resolveDate(_ text: String?) {
        if let text {
            core.submit_date(pageDeck, text)
        } else {
            core.dialog_dismissed()
        }
        drainEffects()
    }

    func resolvePage(_ page: Int?) {
        if let page {
            core.submit_page(pageDeck, UInt(page))
        } else {
            core.dialog_dismissed()
        }
        drainEffects()
    }
    /// The dialog's headline/body text (confirm question, password prompt, progress title).
    private(set) var dialogMessage = ""
    /// Inline error under the password field after a wrong attempt ("" = none).
    private(set) var passwordError = ""
    /// The password field's live contents (view-bound; scrubbed on submit/close).
    var passwordEntry = ""
    /// The "Ask about image" question field's live contents (task #44; view-bound).
    var askEntry = ""
    /// The Export panel's Custom size field while a number is being typed (view-bound); nil
    /// when it shows the core's. Entered on Return, Tab or a click away; Esc drops it.
    var exportSizeEdit: String?
    /// Esc dropped the Custom field's edit: ignore the text the field writes back as it gives
    /// up focus, until it's focused again.
    @ObservationIgnored var exportSizeEditCancelled = false
    /// The password sheet's "Checking…" state while a submitted entry is verified.
    private(set) var dialogChecking = false
    /// Loading sheet: decompressed fraction (0 until the archive header sets a total).
    private(set) var progressFraction: Double = 0
    /// Scanning sheet: supported images found so far / the folder being walked.
    private(set) var scanFound = 0
    private(set) var scanCurrentDir = ""

    /// The ambient scan pill (task #54, ④): a non-blocking, top-center progress element that
    /// replaces the modal Scanning dialog and the old in-canvas chip — you keep browsing the
    /// photos already streaming in while the rest of a big folder scans. Refreshed each pump
    /// (a scan keeps the pump running) from the Rust worker handle.
    private(set) var discNotice: (id: UInt64, reason: String)?
    private(set) var scanPillVisible = false
    private(set) var scanPillName = ""
    /// Another drive is still being asked what there is to open, so nothing is counted yet.
    private(set) var scanPillOpening = false
    private(set) var scanPillFound = 0
    private(set) var scanPillCurrent = ""

    /// The unified native toast (every `show_toast` fires one now that the core suppresses the
    /// HUD raster) — a bottom-center SwiftUI pill. `toastSeq` increments per toast so the view
    /// re-animates even for a repeated message; the core expires it (`toastVisible` → false).
    private(set) var toastVisible = false
    private(set) var toastMessage = ""
    private(set) var toastIcon = 0
    private(set) var toastSeq: UInt64 = 0

    /// The export notice (task #89) — "Exported name.png", click to show it in Finder. The
    /// core owns its lifetime (see `ExportNoticeView`); polled each pump like the toast.
    private(set) var exportNoticeVisible = false
    private(set) var exportNoticeMessage = ""
    private(set) var exportNoticeSeq: UInt64 = 0
    /// A click on it undoes what it says, instead of showing a file.
    private(set) var exportNoticeUndoes = false

    /// The one-line info readout (`i`) — the last HUD element to go native. `rel · W×H ·
    /// CODEC[· Live]`, in a small bottom-corner pill; `align` is 0 left / 1 center / 2 right.
    private(set) var infoLineVisible = false
    /// The date of the photo going by while someone moves fast. It keeps the last one while it fades.
    private(set) var datePassing = PassingDateFormat.Written()
    @ObservationIgnored private var datePassingStamp = ""
    @ObservationIgnored private var datePassingFormat = PassingDateFormat(.iso, date: "", time: "")
    private(set) var datePassingVisible = false
    private(set) var infoLineText = ""
    private(set) var infoLineCodec = ""
    private(set) var infoLineIsLive = false
    private(set) var infoLineIsShared = false
    private(set) var infoLineIsAnimated = false
    private(set) var infoLineIsVideo = false
    private(set) var infoLineIsAudio = false
    /// In place of a cover, for a song that has none.
    private(set) var songCard: SongCard?
    /// A tracker module's notes while it plays, and how loud each channel is.
    private(set) var moduleNotes: ModuleNotes?
    @ObservationIgnored private(set) var moduleRows: [NoteRow] = []
    @ObservationIgnored private var moduleRowsKey: UInt64 = 0
    @ObservationIgnored private(set) var moduleLevels: [Float] = []
    /// These show them without going through SwiftUI.
    @ObservationIgnored weak var noteRows: NoteRowsView?
    @ObservationIgnored weak var levelBars: LevelBarsView?
    /// Under the cover of a song, once it has been read.
    private(set) var waveform: Waveform?
    private(set) var waveformTools: WaveformTools?
    /// It's told where it is without drawing anything else.
    @ObservationIgnored weak var waveformStrip: WaveformStripView?
    @ObservationIgnored private var spectrogram: Spectrogram?
    private(set) var infoLineAlign = 2

    /// The info-line **playback row** (task 79.9 phase 5): a play/pause button + a
    /// click/drag scrubber + elapsed/total, shown while a video is active and the
    /// info line is visible. Two clock sources behind the same vars: a native
    /// video's AVPlayer periodic time observer, or — for a session-backed (FFmpeg,
    /// task #84 §8) video — the pump polling the core's session clock.
    private(set) var videoControlsVisible = false
    /// The controls are for a song.
    private(set) var songPlaying = false
    private(set) var videoElapsed = "0:00"
    private(set) var videoTotal = ""
    private(set) var videoFraction = 0.0
    // The clock pauses for intermediate seeks. Only the user's playback
    // intent should change the button, its help and its accessibility label.
    @ObservationIgnored private(set) var videoPlaying = false
    private(set) var movieShowsPause = false
    private(set) var movieLevel: UInt8 = 100
    private(set) var playbackSpeed: Float = 1
    private(set) var hasOtherItems = false
    private(set) var hasTitlePicker = false
    private(set) var browseTitlesLabel = ""
    private(set) var movieSession: UInt64 = 0
    private(set) var movieTracksKnown = false
    var movieGain: Float { core.movie_gain() }

    // AVFoundation can play between preview seeks. Silence only the
    // current presenter, leaving the user's mute and volume settings alone.
    @ObservationIgnored private var nativeScrubSession: UInt64?

    private func applyNativeGain() {
        if let nv = nativeVideo {
            nv.setGain(nativeScrubSession == nv.sessionId ? 0 : movieGain)
        } else if let sbv = sampleBufferVideo {
            sbv.setGain(nativeScrubSession == sbv.sessionId ? 0 : movieGain)
        }
    }

    private func setNativeScrubbing(_ held: Bool) {
        let id = held ? (nativeVideo?.sessionId ?? sampleBufferVideo?.sessionId) : nil
        guard id != nativeScrubSession else { return }
        nativeScrubSession = id
        applyNativeGain()
    }

    #if BLAZE_MOVIE_LAB
    // Observe the same state the host consumes, including the last toolbar update.
    var labPhotoPlaying: Bool { core.motion_playing() }
    var labPhotoSession: Bool { core.live_session_shown() }
    var labPhotoControls: Bool {
        lastPlaying == labPhotoPlaying && !videoShowing && !videoControlsVisible &&
            core.media_session_id() == 0 && core.video_controls_session_id() == 0
    }
    var nativeOutputGain: Float? { nativeVideo?.outputGain ?? sampleBufferVideo?.outputGain }
    #endif

    func setMovieLevel(_ level: UInt8) {
        guard level != movieLevel, videoShowing else { return }
        core.set_movie_level(level)
        // Apply gain before draining a possible unmute to avoid a full-level transient.
        applyNativeGain()
        sessionAudio?.setGain(movieGain)
        movieLevel = core.movie_level()
        kick()
        drainEffects()
    }

    /// How fast what's playing plays, for the menu.
    var playingSpeed: Float? { videoShowing ? core.playback_speed() : nil }

    func setPlaybackSpeed(_ speed: Float) {
        core.set_playback_speed(speed)
        playbackSpeed = core.playback_speed()
        kick()
        drainEffects()
    }

    private(set) var chapters: [MovieChapter] = []
    // Freeze the timeline's endpoints for a drag. Hovering pins the bar
    // against fading but must not hide buttons when a late probe finishes.
    private var scrubChapterButtons: Bool?
    var chapterButtons: Bool { scrubChapterButtons ?? (chapters.count > 1) }
    private(set) var canPreviousChapter = false
    private(set) var canNextChapter = false
    private(set) var chapterDuration = 0.0
    @ObservationIgnored private var chapterSession: UInt64 = 0
    /// Whether the displayed item plays through the core's `VideoSession` (the FFmpeg
    /// route) — edge-tracked in `pump()` to reset the scrubber on a fresh session.
    @ObservationIgnored private var sessionVideoActive = false
    @ObservationIgnored private let displayAwake = DisplayAwake()
    @ObservationIgnored private lazy var mediaPlayback = MediaPlaybackControls { [weak self] id, command in
        guard let self, command.shouldToggle(
            // What the button says, for that's what the command is about: during a seek the clock stands.
            session: id, current: core.media_session_id(), playing: core.video_shows_pause()
        ) else { return }
        toggleVideoPlay()
    }
    // A tooltip, a scrubber drag and a popover can all stop canvas mouse moves.
    // Only the last interaction to end should restart the bar's fade timer.
    @ObservationIgnored private var videoBarHovered = false
    @ObservationIgnored private var videoPickerOpen = false
    private var videoBarInUse: Bool { videoBarHovered || scrubChapterButtons != nil || videoPickerOpen }

    /// While a scrubber seek is settling, the fraction the knob (and time label) should hold
    /// — the *target* — so a ~20 Hz progress report at the pre-seek position can't snap the
    /// knob back before the seek visually lands (plan §H3: the scrubber-flash symptom — click
    /// ahead, jump to target, snap back, land on target). Set on each fractional seek (the
    /// latest wins, so a superseding scrub replaces it); cleared when a report reaches the
    /// target in the seek's direction (the landing), or on a new/ended/failed video. `nil` =
    /// not settling, so the knob tracks the live playhead. A stalled seek (H1) simply stays
    /// pinned at the target, which is the correct scrubber behaviour regardless of H1's fix.
    @ObservationIgnored private var pendingSeekTarget: Double?
    /// Whether subtitles are switched on (the `C` state) — the picker button fills its icon
    /// on this, so it must be observable rather than read through on each draw. Refreshed in
    /// `pump()` while the controls are up.
    private(set) var subtitlesOn = false
    /// A recording's words can be shown, so the bar has the button (task #305).
    private(set) var offersSongWords = false
    private(set) var songWords: SongWords?

    /// The subtitle overlay (task #90): the core rasterizes the cue — shaping, outline,
    /// shadow, background, placement — and hands us a bitmap and a rect. The whole Swift
    /// side is "draw this image there", so macOS and winit can never disagree about what a
    /// subtitle looks like.
    private(set) var subtitleImage: CGImage?
    private(set) var subtitleRect: CGRect = .zero
    /// The generation of `subtitleImage`. A cue lives for seconds, so this is unchanged on
    /// nearly every frame — and an unchanged generation transfers no pixels.
    @ObservationIgnored private var subtitleGen: UInt64 = 0

    /// The native play hint (▶ / Live Photo on a motion item) — the last on-image HUD overlay
    /// to go native. `kind`: 0 none / 1 Live Photo / 2 animation. It flashes for ~3s on a fresh
    /// motion item, hover holds it open, and a click (or P) plays.
    private(set) var playHintVisible = false
    private(set) var playHintKind = 0
    @ObservationIgnored private var playHintSeq: UInt64 = 0
    @ObservationIgnored private var playHintHovered = false
    @ObservationIgnored private var playHintFadeTask: Task<Void, Never>?

    /// The archive **door card** (task #105): an archive on disk is a typed deck item whose
    /// frame is a 1×1 transparent sentinel — it draws nothing — so this card is its entire
    /// on-screen presence. Refreshed every pump (three small strings, only while a door is
    /// up); `doorVisible` is the gate everything else hangs off.
    ///
    /// It has no play hint and no fade: unlike the pill, the card is the item's *content*,
    /// not a nag about it, so it stays put — including while blazing, where suppressing it
    /// would leave an entirely blank screen.
    private(set) var doorVisible = false
    /// The card of a selected file that Blaze can't show (task #452), and the picture in that file.
    private(set) var otherCard: OtherCard?
    private(set) var otherCardPicture: CGImage?
    /// Where it is in the window. A click on it is about the file in the list, and the list keeps the keys.
    @ObservationIgnored var otherCardFrame = CGRect.zero
    @ObservationIgnored private var otherCardSeq: UInt64 = 0
    @ObservationIgnored private var otherCardUsual = Elsewhere.Usual()
    /// A text file is on the screen (task #173), and the view that draws it.
    private(set) var textVisible = false
    /// The page that was made from it, such as Markdown's. 0: its source is on the screen.
    private(set) var textPageNumber: UInt64 = 0
    /// For a file with more than one side: its picture or page, its formatted text, its source.
    private(set) var fileSides: FileSides?
    /// The book's page is a photo, and this is what the arrows below it say.
    private(set) var bookWays: BookWays.What?
    @ObservationIgnored private var bookWaysSaid = ""
    /// The book's contents, while they're in the left pane. And whether it has any, for the tab beside the others.
    private(set) var bookContents: BookContents?
    var bookHasContents = false // set here, and by a test
    @ObservationIgnored private var bookContentsSeq: UInt64 = 0
    @ObservationIgnored private(set) lazy var markdown = MarkdownView(source: text)
    @ObservationIgnored weak var textFile: TextFileView?
    @ObservationIgnored private(set) lazy var text = TextFileCore(core: core, model: self)
    @ObservationIgnored private(set) lazy var textFinder = TextFinder(text: text)

    @ObservationIgnored private lazy var textMenu = TextMenu(model: self)

    /// View > Show: let the viewer stop on this kind of files, or pass over them.
    func viewKind(_ kind: Int, _ on: Bool) {
        core.view_kind(UInt8(kind), on)
        kick()
    }

    /// Where a text begins: below the toolbar, and below the field that looks for words and the switch to the source, so that they cover none.
    var textTop: CGFloat { controlsTop + (textFinder.shown || fileSides != nil ? 48 : 0) }

    /// Where the switch and that field begin. Quick full screen goes up to the edge of the screen, and on a MacBook the notch covers the middle of the first line there. A
    /// photo is left as it is, as the owner wants it, and a text begins below (2027-01-02).
    var controlsTop: CGFloat { glassTopInsetPoints + notch }
    private(set) var notch: CGFloat = 0

    func toggleBookContents() {
        core.toggle_book_contents()
        kick()
    }

    func goInContents(to line: Int) {
        core.book_contents_go(UInt32(line))
        kick()
    }

    func foldInContents(_ line: Int) {
        core.book_contents_fold(UInt32(line))
        kick()
    }

    /// An arrow below a book's photo was clicked.
    func turnBook(_ on: Bool) {
        _ = core.book_turn(on)
        kick()
    }

    func nameInBook(of part: Int) -> String { core.book_part_says(UInt32(part)).toString() }

    func goInBook(to part: Int) {
        core.book_go_to(UInt32(part))
        kick()
    }

    /// The switch between them was clicked.
    func show(_ side: FileSides.Side) {
        core.text_show_side(side.rawValue)
        kick()
    }

    func closeTextFinder() {
        textFinder.close()
        focusPhoto()
    }
    private(set) var doorName = ""
    private(set) var doorFormat = ""
    private(set) var doorShortcut = ""
    /// What's in it. `nil` when nothing can be said about that.
    private(set) var doorContents: DoorContents?
    /// The `FILE_ID.DIZ` of the ZIP on screen (task #173), for its card, and the core's number for it: its pixels cross when that's another, never every tick.
    private(set) var doorDiz: DoorDiz?
    @ObservationIgnored private var doorDizID: UInt64 = 0

    /// A genuinely undecodable file's reason (task #127): non-empty when the item on
    /// screen could not be decoded by any rung of the recovery ladder, so the canvas
    /// shows a "can't display this image" placeholder instead of a black void and a
    /// spinning pie. Tracks the item actually presented (pulled each pump like the door
    /// card), never persisted.
    private(set) var decodeError = ""
    private(set) var decodeErrorName = ""
    /// The failure is only information (#171): a valid file with nothing to show, such as an
    /// OpenSCAD file of values for other designs. The placeholder reads as a note then.
    private(set) var decodeIsInfo = false
    /// The title of that note ("Nothing to Show", or what the file is).
    private(set) var decodeTitle = ""
    private(set) var pdfLocked = false
    /// The card on screen is about an Apple photo library.
    private(set) var photoLibraryHere = false
    var decodeFailed: Bool { !decodeError.isEmpty }

    // MARK: - Native rich panels (task #54, mac-first) — the first is Help

    /// Whether the native SwiftUI Help panel should show, and its sections — refreshed
    /// from the core on a `PanelsChanged` marker (`refreshHelp`). The core suppresses
    /// Help's HUD rasterization while this host presents it, so there's no double-draw.
    private(set) var helpVisible = false
    private(set) var contextGuide: Documentation.Guide?
    private(set) var helpSections: [HelpSection] = []
    /// Whether the native empty-state Open panel (the welcome surface) should show —
    /// true when no photos are loaded. Refreshed on the same `PanelsChanged` marker.
    private(set) var openPanelVisible = false
    /// The native Inspector panel (Details/Text/Describe tabs) — visibility, selected
    /// tab (0/1/2), and the active tab's rows, all refreshed on `PanelsChanged`
    /// (`refreshInspector`). The core re-signals on async OCR / describe results too.
    private(set) var inspectorVisible = false
    private(set) var inspectorTab = 0
    /// The ones that the file on screen has.
    private(set) var inspectorTabs = [0, 1, 2]
    // The Transcript tab (task #293).
    private(set) var transcript = Transcript()
    private(set) var transcriptStatus = ""
    /// How much of it there is, from 0 to 1, until all of it is there.
    private(set) var transcriptProgress: Double?
    /// While speakers are told apart: how far that is, from 0 to 1.
    private(set) var speakersHeard: Double?
    /// It can't be transcribed. The status says why.
    private(set) var transcriptTrouble = false
    /// The language it's in, as a tag, and the one that was chosen in the menu, if any.
    private(set) var speechLanguage = ""
    private(set) var speechLanguageChosen = ""
    let speech = SpeechLanguages()
    /// The film's own subtitles that can be read instead.
    private(set) var transcriptTracks: [TranscriptTrack] = []

    /// Whether speakers can be told apart, and are.
    enum SpeakersOffer: UInt8 { case no, missing, fetching, off, on }
    private(set) var speakersOffer = SpeakersOffer.no
    /// Somebody types a speaker's name.
    @ObservationIgnored var speakerNaming = false

    struct TranscriptTrack: Equatable {
        let name: String
        let isShown: Bool
    }
    private(set) var transcriptHere: Transcript.Place?
    /// Its search field has the keyboard.
    @ObservationIgnored var transcriptTyping = false
    /// Counts the times that somebody asked for the field.
    private(set) var transcriptSearchAsked = 0
    /// Goes up with everything that's chosen in the Transcript tab's menu.
    @ObservationIgnored private var transcriptChoices = 0
    private var transcriptItem: String { core.transcript_item().toString() }
    private(set) var transcriptKey: TranscriptKey?

    struct TranscriptKey: Equatable {
        enum Kind { case next, previous, go, leave }
        let kind: Kind
        let number: Int

        /// What a key does while the search field is typed in. `nil`: it's the field's own. While an input method is
        /// in the middle of a word (`composing`), all of them are: Return confirms the word, the arrows choose among
        /// the candidates and Esc gives the word up. The key monitor comes before the input method, so a key taken
        /// here never reached it.
        static func kind(for name: String, composing: Bool) -> Kind? {
            if composing { return nil }
            // By the core's names for the keys, which is what the key monitor has.
            return switch name {
            case KeyMap.Name.escape: .leave
            case KeyMap.Name.enter, KeyMap.Name.numpadEnter: .go
            case KeyMap.Name.down: .next
            case KeyMap.Name.up: .previous
            default: nil
            }
        }
    }

    /// The time over the paragraph that's heard.
    var transcriptHereTime: String? {
        transcriptHere.flatMap { transcript.paragraphs.indices.contains($0.paragraph) ? transcript.paragraphs[$0.paragraph].time : nil }
    }
    /// What each tool beside the picture shows, by the core's number for it: 0 Details, 1 Text, 2 Describe,
    /// 3 Transcript, which has a view of its own and no rows (task #351). A tool's rows are its own: they're
    /// laid out again only when the core has others for it, and another tool's stay as they are.
    /// Only this class and its tests write them.
    var toolRows: [[InspectorRow]] = Array(repeating: [], count: 4)
    /// Whether a tool can be shown alongside the Inspector's tabs: a trial behind a switch, off for everybody
    /// (task #351, `ToolsTrial.swift`). The trial copy says so in its Info.plist, and a test sets it.
    @ObservationIgnored var toolsTrial = ProcessInfo.processInfo.environment["BLAZE_TOOLS"] == "1"
        || Bundle.main.object(forInfoDictionaryKey: "BlazeTools") as? Bool == true
    /// The tool that somebody asked to see alongside the tabs, for as long as the app runs.
    private(set) var toolAlongside: Int?
    /// The tools that the core was last told are on screen, as bits. 0: the Inspector's one tab, as ever.
    @ObservationIgnored private var toolsSaid: UInt8 = 0
    /// Export mode's panel (task #89, rung 2) — it takes the Inspector's slot. Visibility and
    /// the model, refreshed on `PanelsChanged` (`refreshExportPanel`).
    private(set) var exportVisible = false
    private(set) var exportPanel = ExportPanelModel()
    /// A control in the Export panel has keyboard focus (Full Keyboard Access, task #89 Q9):
    /// the key monitor hands keys to it rather than the viewer. Mirrored from the view.
    @ObservationIgnored var exportPanelFocused = false
    /// Bumped to move keyboard focus into the Export panel (Tab, with Full Keyboard Access).
    private(set) var exportFocusRequest = 0
    /// The native folder tree (⇧F) — visibility and the current photo's folder hierarchy
    /// as a flat, depth-indented row list, refreshed on `PanelsChanged` (`refreshTree`).
    /// A native list scrolls, so every derived row shows (no HUD paging).
    private(set) var treeVisible = false
    /// The rows stay in the core, which can have many thousands. The panel asks for those in sight (`treeRow`, task #311).
    private(set) var treeRowCount = 0
    private(set) var treeCurrentRow: Int?
    /// Changes with the rows.
    private var treeStamp: UInt64 = 0
    /// The core's number for the rows it was last asked for.
    @ObservationIgnored private var treeVersion: UInt64 = 0
    /// The current photo's folder path — the tree view scrolls the current row into view
    /// when this changes (so advancing to an off-screen folder pulls it back into view),
    /// keyed off the folder itself so an unrelated expand/collapse doesn't yank the scroll.
    private(set) var currentTreePath = ""
    /// Whether the Finder tree (chevron expand/collapse, name-to-open) is active — else
    /// the flat v1 archive tree (click-to-activate). Drives the row rendering + actions.
    private(set) var treeUsesFs = false
    /// The rows are a photo library's albums (task #88).
    private(set) var treeIsLibrary = false
    /// The way to the newest photo of the open album: 0 = this is it, 1 = up the list, 2 = down.
    private(set) var newestArrow: UInt8 = 0
    /// What to say about the album on screen when it has no photos, or "".
    private(set) var emptyAlbum = ""
    /// The native Thumbnails strip (⇧T, task #83) — the left pane's second tab.
    /// Visibility + the virtual row count + the current highlight + the store's
    /// change counter, refreshed on `PanelsChanged` (`refreshThumbs`).
    private(set) var thumbsVisible = false
    private(set) var leftTab = 0
    private(set) var thumbCount = 0
    private(set) var thumbCurrent = -1
    private(set) var thumbDirty: UInt64 = 0
    /// What's selected (task #259). `thumbItems` = the photos in the Selected view, `nil` = all.
    private(set) var thumbItems: [Int]?
    private(set) var selectionChanges: UInt64 = 0
    /// The checked files that commands mean, in other folders, too. And those that the Thumbnails panel can show, which are the ones of its folder.
    private(set) var selectedCount = 0
    private(set) var selectedInPanel = 0
    /// "2 in other folders", or "".
    private(set) var selectedElsewhere = ""
    private(set) var selectedOnly = false
    /// "Move to…", or "Copy to…" when all of Quick Sort's folders get copies.
    private(set) var sortSelectedButton = "Move to…"
    /// Some of them are files, so they can be moved.
    private(set) var selectedFiles = false
    /// An open photo library that can be changed (task #258), and whether photos can be taken out of the
    /// album on screen.
    private(set) var canChangeLibrary = false
    private(set) var canRemoveFromAlbum = false
    /// "4 photos", "1 video", "3 items".
    private(set) var selectedWords = ""
    /// The photo on screen is selected.
    private(set) var selectedHere = false
    /// The small count that leads to what's selected is there (task #283).
    private(set) var selectionCountShown = false
    /// The pending follow-scroll command (item + generation), pulled from the
    /// core; `thumbScrollSeq` bumps so the panel's `.onChange` fires even when
    /// the same item repeats.
    private(set) var thumbScrollItem = -1
    private(set) var thumbScrollGen: UInt64 = 0
    private(set) var thumbScrollSeq: UInt64 = 0
    /// Folder ancestry ends with the document itself while browsing PDF pages.
    private(set) var breadcrumbIsDocument = false
    private(set) var breadcrumbPath = ""
    private(set) var breadcrumbArchive = ""
    /// Per-cell NSImage cache keyed by playlist index; entries carry the store
    /// generation they were built from (pull-once, plan §8). Bounded: pruned
    /// around the most recent pull; emptied when the tab closes.
    private var thumbImages: [Int: (gen: UInt64, image: NSImage)] = [:]
    /// The door artwork (task #105), built on first use and kept for the process — see
    /// `doorArtwork()`. Unlike `thumbImages` there is nothing to key it by and nothing to
    /// evict: one static asset serves every archive kind, card and strip cell alike.
    @ObservationIgnored private var doorArtLoaded = false
    @ObservationIgnored private var doorArtImage: NSImage?
    /// The decode-error placeholder artwork (task #127) — the burning Polaroid, built on
    /// first use and kept for the process, exactly like the door art above.
    @ObservationIgnored private var fireArtLoaded = false
    @ObservationIgnored private var fireArtImage: NSImage?
    @ObservationIgnored private var padlockLoaded = false
    @ObservationIgnored private var padlockImage: NSImage?
    @ObservationIgnored private var pdfPageLoaded = false
    @ObservationIgnored private var pdfPageImage: NSImage?
    /// User-resizable panel widths (drag the inner edge). The defaults are the minimums;
    /// session-persistent (survive close/reopen) — disk persistence is a later slice.
    /// ONE width for the whole left pane, whichever tab shows (the Inspector
    /// idiom — owner call 2026-07-12): switching tabs never resizes the panel.
    var treeWidth: CGFloat = 280
    var inspectorWidth: CGFloat = 360
    /// The shared native-panel background opacity (0.5–1.0), from the Settings "Panel opacity"
    /// slider — fed to `panelBackground`. Refreshed on load + on every settings edit so a
    /// live slider drag updates the tree / inspector / scan pill / toast immediately.
    private(set) var panelOpacity: Double = 0.92
    /// An NSAlert sheet (confirm/message) is up — gates the key monitor like `panelOpen`.
    @ObservationIgnored var alertUp = false
    /// Blaze waits for an answer: a question, a sheet or an Open panel is up. The photo behind it can't be seen to by keys, and by menu commands neither.
    var isAsking: Bool { panelOpen || alertUp || activeSheet != nil }
    /// Opens the SwiftUI Settings scene — injected by the root view (`openSettings` is an
    /// Environment action only a view can reach).
    @ObservationIgnored var openSettingsAction: (() -> Void)?

    @ObservationIgnored private var keyMonitor: Any?
    @ObservationIgnored private var mouseMonitor: Any?
    @ObservationIgnored private var focusObserver: NSObjectProtocol?
    /// Prints the `--metrics` report on quit (task #78) — see `init`.
    @ObservationIgnored private var metricsObserver: NSObjectProtocol?
    @ObservationIgnored private var keyLossObserver: NSObjectProtocol?
    @ObservationIgnored private var frontObserver: NSObjectProtocol?
    @ObservationIgnored private var driveObservers: [NSObjectProtocol] = []
    @ObservationIgnored private var motionObserver: NSObjectProtocol?
    @ObservationIgnored private var keyGainObserver: NSObjectProtocol?
    @ObservationIgnored private var menuTrackObservers: [NSObjectProtocol] = []
    /// Open menus being tracked (menu bar or context menu). While non-zero,
    /// `assertWindowChrome` must not touch the window — a `styleMask` write during menu
    /// tracking makes AppKit dismiss the open menu, and the pump runs in `.common` mode
    /// so a drain can land mid-tracking. (Defensive: the 2026-07-02 "menus snap shut"
    /// report turned out to be macOS High Performance Screen Sharing doing this to every
    /// app — but the styleMask hazard is real, so the guard stays.)
    @ObservationIgnored private var menuTrackingDepth = 0
    /// The display-synchronized frame pump (owned by the canvas view, which creates and
    /// invalidates it with the layer). Nil until the canvas attaches.
    @ObservationIgnored var framePump: FramePump?
    /// A precise off-link wake for a far-out `SetWake` deadline (slideshow dwell, the
    /// Live Photo revert) — cheaper than running the display link the whole wait.
    @ObservationIgnored private var wakeTimer: Timer?
    /// The core's latest wake request, as seconds-from-drain: nil = idle until an event.
    @ObservationIgnored private var requestedWakeDelay: Double?

    init(testPlaces: BrowsePlaces? = nil) {
        self.testPlaces = testPlaces
        // Also remove folder history left by earlier versions.
        Self.forgetPanelFolderMemory()
        // Headless viewport at the main screen's pixel size (the live CAMetalLayer surface
        // is NS1 item 2; real construction over a photo source is item 3).
        let screen = NSScreen.main
        let scale = screen?.backingScaleFactor ?? 2.0
        let frame = screen?.frame ?? NSRect(x: 0, y: 0, width: 1920, height: 1080)
        core = AppCoreHandle(
            UInt32(frame.width * scale),
            UInt32(frame.height * scale),
            Float(scale)
        )
        core.set_waker(UInt(bitPattern: unsafeBitCast(wakeFramePump, to: Int.self)))
        Self.awake = self
        log("AppCoreHandle created (\(Int(frame.width * scale))×\(Int(frame.height * scale)) @\(scale)x)")

        // Apply the CLI session overrides (task #78) IMMEDIATELY — before anything reads
        // `startup_fullscreen` / `effective_appearance` / the menu state, so a `--theme` /
        // `--fullscreen` / `--mute` launch wears its override from the first frame. The
        // preflight (Launch.preflight, in the App init) already gated help/version/usage
        // errors, so this parse cannot fail; the positional paths it stashes are opened by
        // `openLaunchPathIfAny` once the canvas exists.
        core.apply_launch_args(Launch.argvVec(), RustString(Launch.versionString))
        // Arm the Apple-Event echo filter: a bare-path launch re-delivers the argv
        // path as a document-open (see Launch.filterLaunchEcho).
        Launch.recordArgvPaths(
            (0..<core.launch_path_count()).map { core.launch_path_at($0).toString() }
        )

        // `--metrics` (task #78): print the core's per-stage p50/p95/p99 summary on quit
        // — the winit shell's post-`run_app` report. Always observed; the report is ""
        // unless the launch enabled metrics, so it's a no-op read otherwise (and stdout
        // on a GUI launch goes to the void, harmlessly).
        metricsObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.mediaPlayback.update(session: 0, playing: false)
                guard let report = self?.core.metrics_report().toString(), !report.isEmpty
                else { return }
                try? FileHandle.standardOutput.write(contentsOf: Data("\n\(report)".utf8))
            }
        }

        installInputForwarding()
    }

    /// Deferred launch work, run from the view's `onAppear` (the window + canvas exist by
    /// then — the winit shell defers its launch into `resumed()` for the same reason):
    /// the CLI's positional paths — stashed Rust-side by `apply_launch_args` in `init` —
    /// open like the winit CLI args: folder → recursive scan (honoring `--recursive` /
    /// `--no-recursive`, else the saved preference), image → its folder with the cursor
    /// on it, .zip/.7z → the archive contents. Consumed exactly once (`open_launch_paths`
    /// is a no-op on a second call).
    ///
    /// Finder and `open -a` use the delegate's URL handler. The app registers
    /// NSTreatUnknownArgumentsAsOpen = NO so bare CLI paths use this path once.
    func openLaunchPathIfAny() {
        guard !launchPathOpened else { return }
        launchPathOpened = true
        followUpdateSetting()
        if core.open_launch_paths() {
            log("open_launch_paths()")
            kick() // the scan/open worker needs the pump polling (as openPaths does)
            drainEffects()
        }
        // A bare launch opens the empty state — nothing is auto-opened (owner call,
        // 2026-07-03: reversed from the brief reopen-last-folder behavior). The
        // remembered last_folder only seeds the Open dialog's start (core-side).
    }

    @ObservationIgnored private var launchPathOpened = false

    // MARK: - Events in

    /// Return or Space that's still down from before, as from choosing the command in the menu bar. It never answers a question: three files went to the Trash before anybody
    /// had read what was asked (Armin, 2026-12-31, on Windows). Only a press of its own does.
    static func isHeldAnswer(_ event: NSEvent) -> Bool {
        let (enter, numpadEnter, space): (UInt16, UInt16, UInt16) = (0x24, 0x4C, 0x31)
        guard event.type == .keyDown, event.isARepeat else { return false }
        return [enter, numpadEnter, space].contains(event.keyCode)
    }

    /// A key press or its release, before anybody else gets it. `nil`: it's used up. A method of its own, so that tests can press keys: nothing could be
    /// typed into the new address field, and only somebody with a keyboard found out (Fabio, 2026-12-30).
    func forward(_ event: NSEvent) -> NSEvent? {
        guard let position = KeyMap.blazeKeyName(for: event.keyCode) else { return event }
        // Escape tracing for the owner-reported "second Esc quits, first is ignored"
        // — shows exactly which gate (panel/alert/sheet) or state ate the press.
        if position == "Escape" {
            log(
                "Esc \(event.type == .keyDown ? "dn" : "up") repeat=\(event.isARepeat) "
                    + "gate: panel=\(panelOpen) alert=\(alertUp) "
                    + "sheet=\(activeSheet?.rawValue ?? "none") "
                    + "key=\(hostWindow?.isKeyWindow == true) "
                    + "target=\(event.window === hostWindow)"
            )
        }
        // The menu of kinds is open: its window or the one behind it has the event, and the key is the menu's.
        if event.type == .keyDown, let keys = browse.menuKeys, keys(event, position) { return nil }
        // Keys drive the viewer only while a native panel (NSOpenPanel), an alert, or
        // a dialog sheet doesn't own the keyboard (don't swallow the password field's
        // typing!) …
        if isAsking {
            return alertUp && Self.isHeldAnswer(event) ? nil : event
        }
        // … and only when the event is aimed at the VIEWER window. Gate on the event's
        // target window, NOT on `isKeyWindow`: key-status restoration after a panel /
        // menu / About-panel close is asynchronous, so for a moment the host window
        // isn't key while key events still target it — an `isKeyWindow` gate ate that
        // press (the owner-reported "first Esc ignored, second quits"). The target-
        // window gate still keeps other key windows to themselves: typing Space in the
        // Settings window must not advance the photo behind it (the monitor is
        // app-wide, and events there target the Settings window, not the host).
        guard let host = hostWindow, event.window === host else {
            return event
        }
        let f = event.modifierFlags
        // Which key this counts as (tasks #343 and #353): the letter or sign printed on it, so that M mutes and
        // ⌘Q quits on a French keyboard too, and its place for a key that prints neither. The core keeps the
        // name until the key is let go, whatever happens to ⌘ or the keyboard layout meanwhile, and everything
        // below goes by it.
        let name: String
        if event.type == .keyDown {
            let (printed, command) = KeyPrint.printed(for: event)
            name = core.key_pressed(position, printed, command, event.isARepeat).toString()
        } else {
            name = core.key_released(position).toString()
        }
        // Full Keyboard Access in Export mode (task #89 Q9). With it on, Tab moves focus
        // into the panel (it hides panels otherwise). While a panel control has focus,
        // keys are the control's: Space toggles, arrows step, Tab moves on, Esc hands
        // focus back to the photo instead of quitting. Key-ups still reach the core, so a
        // key held when focus moved can't stick; ⌘ chords take the usual path below.
        if exportVisible && !f.contains(.command) {
            let focused = exportPanelFocused && host.firstResponder !== canvasView
            if focused {
                if event.type == .keyUp {
                    core.key_up(name)
                    kick()
                    drainEffects()
                    return event
                }
                if name == KeyMap.Name.escape {
                    // Esc drops a half-typed Custom size.
                    exportSizeEdit = nil
                    exportSizeEditCancelled = true
                    exportPanelFocused = false
                    host.makeFirstResponder(canvasView)
                    return nil
                }
                return event
            }
            if name == KeyMap.Name.tab, event.type == .keyDown, !event.isARepeat,
                f.intersection([.control, .option, .shift]).isEmpty,
                NSApp.isFullKeyboardAccessEnabled
            {
                exportFocusRequest += 1
                return nil
            }
        }
        // ⌘F in a text file looks for words in it (task #173), unless somebody is at work in Browse.
        if event.type == .keyDown, name.uppercased() == "F", textVisible, !browse.state.hasKeys,
            f.intersection([.command, .control, .option, .shift]) == .command,
            !core.key_is_bound(name, false, false, false, true)
        {
            textFinder.open()
            return nil
        }
        // ⌘F with the transcript open, unless somebody is at work in Browse.
        if event.type == .keyDown, name.uppercased() == "F", toolOnScreen(InspectorTool.transcript),
            !browse.state.hasKeys,
            f.intersection([.command, .control, .option, .shift]) == .command,
            !core.key_is_bound(name, false, false, false, true)
        {
            transcriptSearchAsked += 1
            return nil
        }
        // Any other ⌘F goes to Browse's filter, and opens Browse for it. What's typed there is the field's.
        if BrowseModel.isOn, event.type == .keyDown, name.uppercased() == "F",
            f.intersection([.command, .control, .option, .shift]) == .command,
            !core.key_is_bound(name, false, false, false, true)
        {
            browse.askForFilter()
            return nil
        }
        if browse.state.visible, event.type == .keyDown {
            let editor = host.firstResponder as? NSTextView
            if editor?.delegate is NSSearchField {
                // ⌘↩ in the filter is about what's selected in the list, as it is in the list it It isn't Export's
                // here, as it is by the photo.
                if name == KeyMap.Name.enter, f.intersection([.command, .control, .option, .shift]) == .command {
                    if !event.isARepeat { browse.viewPicked() }
                    return nil
                }
                if !f.contains(.command) { return event }
            }
            // ⌘↩ goes there, as Return does, and exports nothing.
            if editor?.delegate is BrowseAddressText, name == KeyMap.Name.enter || name == KeyMap.Name.numpadEnter, f.contains(.command) {
                if !event.isARepeat { browse.addressGo() }
                return nil
            }
            // A new name for a file is being typed (task #360). No key means anything to Browse or to the viewer then:
            // Space, the arrows and ⌫ are the text's. ⌘↩ takes the name as Return does, and exports nothing.
            if let field = editor?.delegate as? BrowseRenameField {
                if name == KeyMap.Name.enter || name == KeyMap.Name.numpadEnter, f.contains(.command) {
                    if !event.isARepeat { (field.delegate as? BrowseRename)?.take() }
                    return nil
                }
                if !f.contains(.command) { return event }
            }
        }
        // Typing a speaker's name. Return and Esc are the field's own.
        if speakerNaming, event.type == .keyDown, !f.contains(.command) { return event }
        // Looking for words in a text file (task #173). ⌘G goes on, also while the keys are the text's.
        if textVisible, textFinder.shown, event.type == .keyDown {
            if f.contains(.command), name.uppercased() == "G", !f.contains(.control), !f.contains(.option) {
                textFinder.next(back: f.contains(.shift))
                return nil
            }
            let composing = TextFocus.isComposing(host.firstResponder)
            if textFinder.typing, !f.contains(.command), let key = TextFinder.key(for: name, shift: f.contains(.shift), composing: composing) {
                if key == .close { closeTextFinder() } else { textFinder.press(key) }
                return nil
            }
        }
        // Typing in the transcript's search field.
        if transcriptTyping, event.type == .keyDown, !f.contains(.command) {
            let composing = TextFocus.isComposing(host.firstResponder)
            guard let kind = TranscriptKey.kind(for: name, composing: composing) else { return event }
            transcriptKey = TranscriptKey(kind: kind, number: (transcriptKey?.number ?? 0) + 1)
            return nil
        }
        // Whatever else somebody is typing in: its keys are its own. Each field used to be named here, and the address field was forgotten: nothing could
        // be typed, and Esc quit Blaze (Fabio, 2026-12-30).
        if event.type == .keyDown, TextFocus.isTyped(host.firstResponder), !f.contains(.command) { return event }
        // ⌘ chords in a text field belong to the text (`TextFocus`). Those that export still do, and Browse's.
        if event.type == .keyDown, f.contains(.command),
            TextFocus.isTyped(host.firstResponder),
            !core.key_passes_text(
                name, f.contains(.control), f.contains(.shift), f.contains(.option), true)
        {
            return event
        }
        // The Globe key with a letter is the Mac's and not Blaze's key of that position: Globe-F for the Mac's full
        // screen (#342), Globe-D for dictation and not Describe, Globe-Control-C for Window > Center and not Copy.
        // A held key isn't the shortcut again and again.
        if MacShortcut.owns(event, in: NSApp.mainMenu) {
            return event.isARepeat ? nil : event
        }
        if event.type == .keyDown {
            // ⌘↩ exports and ⇧⌘E may: a size typed into the Custom field goes first.
            if f.contains(.command), exportSizeEdit != nil { flushExportSizeEdit() }
            // Only the window knows about its own full screen, where Esc may ask first and F leaves it.
            if !event.isARepeat { tellAboutNativeFullScreen() }
            // In Browse's list, letters lead to a name (the owner, 2026-12-30).
            if browse.state.visible,
                core.browse_type(
                    name, f.contains(.control), f.contains(.shift), f.contains(.option), f.contains(.command), event.characters ?? "", event.isARepeat)
            {
                kick()
                drainEffects()
                return nil
            }
            core.key_down(
                name,
                f.contains(.control),
                f.contains(.shift),
                f.contains(.option),
                f.contains(.command),
                event.isARepeat
            )
        } else {
            core.key_up(name)
        }
        kick() // a hold/nav may have started — run the pump
        drainEffects()
        // Keep the toolbar in step with keyboard-driven state the effect markers don't
        // cover — notably the slideshow interval (`[` / `]`), which only toasts. Discrete
        // presses only (skip OS auto-repeat) to stay off any held-key fast path — plus
        // every key-up: a held `[` / `]` accelerates on the core's *tick* (task #140), not
        // on these events, so its later steps would otherwise leave the label stale. The
        // toast shows the live value during the hold; the label catches up on release.
        if event.type == .keyUp || !event.isARepeat { syncToolbar() }
        // ⌘ chords are passed on rather than eaten, or the menu's own ⌘O / ⌘Q / ⌘, would
        // never fire — *unless* the keymap binds this one. ⌘↓ (Open, the Finder chord —
        // task #105) is bound here and in no menu, so forwarding it would act AND then
        // let AppKit answer the unmatched key equivalent with a beep. Ask the core
        // rather than naming chords here: the keymap is where bindings live, and it's
        // user-editable.
        guard f.contains(.command) else { return nil }
        let mine = core.key_is_bound(
            name, f.contains(.control), f.contains(.shift), f.contains(.option), true)
        // The Go menu has ⌘↑ for the viewer, and Browse has just used it. And a held key is the menu's command once.
        let used = core.browse_took_key()
        guard MenuChord.passesOn(event, bound: mine, usedByBrowse: used, menu: NSApp.mainMenu) else { return nil }
        if let gray = menuBar?.grayCommand(for: event) {
            dispatchMenuAction(gray)
            return nil
        }
        return event
    }

    private func installInputForwarding() {
        // A local monitor sees key events before the responder chain; returning nil swallows
        // them (no system beep). The full physical-key map lives in `KeyMap` (NS1 item 4).
        // ⌘-chords are forwarded to the core (a custom keymap may bind one; unbound ⌘ never
        // falls through to the bare key — the contract's logo rule) but ALSO passed on to
        // AppKit, so the standard menu shortcuts (⌘Q, ⌘W, ⌘M, …) keep working.
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp]) { [weak self] event in
            guard let self else { return event }
            return forward(event)
        }

        mouseMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] event in
            self?.pressed(in: event.window, at: event.locationInWindow)
            return event
        }

        // The focus-loss release net: held keys are cleared so nothing keeps blazing —
        // on app deactivation AND on the window losing key status (a dialog opening).
        focusObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didResignActiveNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.releaseVideoBar()
                self?.forwardFocusLost("app didResignActive")
            }
        }
        // Somebody comes back from the Finder, where they may have put something into this folder or taken it away. Browse reads its folder
        // again, and the core says when what's in the viewer is gone.
        frontObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.cameToFront() }
        }
        for (name, there) in [(NSWorkspace.didUnmountNotification, false), (NSWorkspace.didMountNotification, true)] {
            let observer = NSWorkspace.shared.notificationCenter.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
                guard let at = (note.userInfo?[NSWorkspace.volumeURLUserInfoKey] as? URL)?.path else { return }
                MainActor.assumeIsolated { self?.aDrive(at, there: there) }
            }
            driveObservers.append(observer)
        }
        // Reduce Motion in System Settings: blinking text in scene art stands still with it on (task #173). The core is told now and
        // whenever it changes.
        core.set_reduce_motion(NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
        motionObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.core.set_reduce_motion(NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
            }
        }
        keyLossObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didResignKeyNotification,
            object: nil,
            queue: .main
        ) { [weak self] note in
            MainActor.assumeIsolated {
                self?.forwardFocusLost(
                    "window didResignKey (\((note.object as? NSWindow)?.title ?? "?"))")
            }
        }
        // Keep the cosmetic keyboard focus on the content whenever the viewer window becomes
        // key. Otherwise AppKit/SwiftUI hands first-responder to the first toolbar control on
        // the first photo open — a blue focus ring that can't be Tabbed off (the SwiftUI-hosted
        // toolbar has no working key-view loop). Keys go through the monitor above, so pinning
        // first responder to the canvas is purely visual. Only touch the host window, and only
        // when a control other than the canvas holds focus (avoid needless churn). Never text:
        // a field being typed in lost the keyboard on the way back from another app, and the
        // next letters drove the viewer (see `TextFocus.keepsKeyboard`).
        keyGainObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didBecomeKeyNotification,
            object: nil,
            queue: .main
        ) { [weak self] note in
            MainActor.assumeIsolated {
                guard let self, let window = note.object as? NSWindow, window === self.hostWindow,
                      let canvas = self.canvasView
                else { return }
                self.restartCursorTimer()
                if window.firstResponder !== canvas, !TextFocus.keepsKeyboard(window.firstResponder) {
                    window.makeFirstResponder(canvas)
                }
            }
        }

        // Menu tracking guard: window-chrome writes are deferred while any menu is open
        // (see menuTrackingDepth), then re-asserted once it closes.
        menuTrackObservers.append(
            NotificationCenter.default.addObserver(
                forName: NSMenu.didBeginTrackingNotification,
                object: nil,
                queue: .main
            ) { [weak self] note in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.menuTrackingDepth += 1
                    if self.menuTrackingDepth == 1, self.isAsking { self.menuBar?.holdBack() }
                    self.core.menu_is_open(true)
                    self.restoreIdleCursor()
                    let title = (note.object as? NSMenu)?.title ?? "?"
                    self.log("menu didBeginTracking \"\(title)\" depth=\(self.menuTrackingDepth)")
                }
            })
        menuTrackObservers.append(
            NotificationCenter.default.addObserver(
                forName: NSMenu.didEndTrackingNotification,
                object: nil,
                queue: .main
            ) { [weak self] note in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.menuTrackingDepth = max(0, self.menuTrackingDepth - 1)
                    let title = (note.object as? NSMenu)?.title ?? "?"
                    self.log("menu didEndTracking \"\(title)\" depth=\(self.menuTrackingDepth)")
                    // Apply any chrome / main-menu clobber that arrived while the
                    // menu was open.
                    if self.menuTrackingDepth == 0 {
                        self.menuBar?.letGo()
                        self.core.menu_is_open(false)
                        self.restartCursorTimer()
                        self.assertWindowChrome()
                        self.reassertMenuBar()
                    }
                }
            })

        AppDelegate.quitHandlers = (
            asks: { [weak self] in self?.asksAboutSelection() ?? false },
            prepare: { [weak self] in self?.core.prepare_to_quit() ?? true },
            poll: { [weak self] in self?.core.poll_exit() ?? 0 },
            failures: { [weak self] in self?.core.take_quit_failures().toString() ?? "" },
            unsaved: { [weak self] in self?.core.library_changes_unsaved().toString() ?? "" }
        )

        // Finder / Dock / "Open with" URLs (application:open:) — route through the same
        // classify-and-open path as a drop. Buffered by AppDelegate if they arrive before
        // this handler is installed (a cold double-click launch).
        AppDelegate.installOpenHandler { [weak self] urls in
            // Drop the document-open echo of a bare-path CLI launch (the same path
            // arrives via parsed argv too); real Finder opens pass through untouched.
            let fresh = Launch.filterLaunchEcho(urls)
            guard !fresh.isEmpty else { return }
            self?.openPaths(fresh.map(\.path))
        }
    }

    /// The app has launched. If nothing came with it, Browse may be the place to begin.
    func startedWithNothing() {
        core.started_with_nothing()
        kick()
        drainEffects()
    }

    private func cameToFront() {
        core.came_to_front()
        kick()
        drainEffects()
        browse.refresh()
    }

    private func forwardFocusLost(_ why: String) {
        restoreIdleCursor()
        log("focusLost ← \(why)")
        pdfText.end()
        core.focus_lost()
        drainEffects()
    }

    // MARK: - Pointer + gestures (forwarded by MetalCanvasNSView)

    /// Pointer moved over the canvas, in physical px, top-left origin (the winit convention).
    func pointerMoved(x: Float, y: Float) {
        core.pointer_moved(x, y)
        // Wake the pump: a move over the bottom controls zone arms the video-line flash
        // (`video_hover_reveal`), which only surfaces as `videoControlsVisible` when `pump()`
        // reconciles. During native playback the pump is otherwise paused (AVPlayer composites
        // itself), so without this a hover would never reveal the controls. The pump re-pauses
        // itself once the flash decays.
        kick()
        drainEffects()
    }

    /// The modifier keys held with a pointer or scroll event. Key presses carry their own; a
    /// drag or swipe needs the live state (Shift slides a 3D model instead of turning it).
    func modifiersChanged(_ flags: NSEvent.ModifierFlags) {
        core.modifiers_changed(
            flags.contains(.control), flags.contains(.shift), flags.contains(.option),
            flags.contains(.command))
    }

    /// Left mouse press/release: on-image controls or drag-to-pan (the core decides).
    func mouseLeft(pressed: Bool) {
        core.mouse_left(pressed)
        kick()
        drainEffects()
    }

    /// Line-precise scroll (mouse wheel notches).
    func scrollLines(x: Float, y: Float) {
        core.scroll_lines(x, y)
        kick()
        drainEffects()
    }

    /// Pixel-precise scroll (trackpad two-finger swipe), already scaled to physical px.
    func scrollPixels(x: Float, y: Float) {
        core.scroll_pixels(x, y)
        kick()
        drainEffects()
    }

    /// Which part of a movement of two fingers this is. The core counts them the same way.
    enum ScrollTouch: UInt8 { case down, lifted, over }

    func scrollTouch(_ touch: ScrollTouch) {
        core.scroll_touch(touch.rawValue)
        kick()
        drainEffects()
    }

    /// Trackpad twist (incremental rotation in degrees, counterclockwise positive).
    func twist(degrees: Float) {
        core.twist(degrees)
        kick()
        drainEffects()
    }

    /// Trackpad pinch (incremental magnification).
    func pinch(delta: Float) {
        core.pinch(delta)
        kick()
        drainEffects()
    }

    /// Trackpad smart-magnify (two-finger double-tap): 100% ↔ fit.
    func doubleTap() {
        core.double_tap()
        kick()
        drainEffects()
    }

    /// The native menu bar. Installed from `onAppear` — SwiftUI writes its own main menu
    /// during launch, so ours must land after it to win.
    @ObservationIgnored private var menuBar: MenuBar?

    /// What the keys print on the keyboard in use, as the core was last told (`KeyPrint.table`). A view that keeps
    /// key names of its own, as Settings > Shortcuts does, reads them anew when this changes.
    private(set) var printedKeys = ""
    @ObservationIgnored private var keyboardLayoutObserver: NSObjectProtocol?

    /// Read the keyboard in use and tell the core what its keys print (task #353). A key counts as what it prints,
    /// and one that the keyboard doesn't print goes by its place and is called by what's on it there: ^ on a
    /// French keyboard for the key that US calls [. Then everything that shows a key's name and isn't the core's
    /// own is spelled anew: the menus' hints and the toolbar's tips. Nothing here keeps a finished name.
    func tellWhatKeysPrint() {
        let table = KeyPrint.read()
        guard table != printedKeys else { return }
        printedKeys = table
        core.set_keyboard(table)
        menuBar?.refreshShortcutBadges()
        syncToolbar()
        drainEffects()
    }

    /// The names follow the keyboard layout when somebody changes it, also while another app is in front.
    private func watchKeyboardLayout() {
        guard keyboardLayoutObserver == nil else { return }
        let changed = Notification.Name(kTISNotifySelectedKeyboardInputSourceChanged as String)
        keyboardLayoutObserver = DistributedNotificationCenter.default().addObserver(
            forName: changed, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.tellWhatKeysPrint() }
        }
    }

    /// The slideshow button's tip, with the two keys that change the interval as they're called on this keyboard and
    /// in this keymap.
    var slideshowTip: String {
        let keys = stepKeys
        return keys.isEmpty ? "Start / stop slideshow" : "Start / stop slideshow (adjust with \(keys))"
    }

    /// "[ and ]", or whatever those two keys are called and bound to. Nothing if one of them has no key.
    var stepKeys: String {
        let faster = core.action_shortcut("slideshow_faster").toString()
        let slower = core.action_shortcut("slideshow_slower").toString()
        return faster.isEmpty || slower.isEmpty ? "" : "\(faster) and \(slower)"
    }

    func installMenuBarIfNeeded() {
        guard menuBar == nil else { return }
        // Before the menus are made, so that their hints are right the first time.
        tellWhatKeysPrint()
        watchKeyboardLayout()
        menuBar = MenuBar(model: self)
        menuBar?.sync(core.menu_state())
        nameFullScreenItem()
        // SwiftUI keeps rewriting the menu bar on scene updates — not just at launch
        // (the F-mode toggle was the repro: its observable flip re-evaluates the window
        // scene). Crucially it guts the installed NSMenu IN PLACE (--pb-f-smoke showed
        // NSApp.mainMenu keeping its identity while our items vanished), so the
        // reliable signal is our menu losing items — watch for that and win the bar
        // back. The async hop defers past SwiftUI's in-flight mutation; reassert's
        // intact check makes the re-install converge (our own build only ADDS items).
        menuClobberObserver = NotificationCenter.default.addObserver(
            forName: NSMenu.didRemoveItemNotification,
            object: nil,
            queue: .main
        ) { [weak self] note in
            MainActor.assumeIsolated {
                guard let self, let menu = note.object as? NSMenu,
                    menu === self.menuBar?.currentMenu
                else { return }
                DispatchQueue.main.async {
                    MainActor.assumeIsolated { self.reassertMenuBar() }
                }
            }
        }
        // Belt-and-braces for the other clobber mechanism (a wholesale replacement of
        // NSApp.mainMenu, should some SwiftUI version switch to it).
        mainMenuObservation = NSApp.observe(\.mainMenu) { [weak self] _, _ in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.reassertMenuBar() }
            }
        }
    }

    @ObservationIgnored private var mainMenuObservation: NSKeyValueObservation?
    @ObservationIgnored private var menuClobberObserver: NSObjectProtocol?

    /// Re-assert the native menu bar unless a menu is open — replacing the main menu
    /// mid-tracking snaps the open menu shut (the `assertWindowChrome` hazard, same
    /// guard); a clobber that lands while a menu is up is re-applied by the
    /// didEndTracking observer.
    private func reassertMenuBar() {
        guard menuTrackingDepth == 0 else { return }
        if menuBar?.reassert() == true {
            // The rebuild starts from defaults — re-apply the live checks/enables.
            menuBar?.sync(core.menu_state())
            nameFullScreenItem()
            log("main menu was clobbered — rebuilt + reinstalled ours")
        }
    }

    /// `--pb-f-smoke` (dev diagnostics): drive the F-mode round trip from inside the
    /// app — toggle borderless fullscreen on, off, then dump the REAL state of
    /// `NSApp.mainMenu` (identity + top-level titles) at each step and quit. Exercises
    /// the exact scene-update path of the owner-reported menu-bar reset without
    /// needing synthetic key events or Accessibility permission.
    func runFSmokeIfRequested() {
        guard ProcessInfo.processInfo.arguments.contains("--pb-f-smoke"),
            !fSmokeStarted // onAppear refires on scene updates — arm exactly once
        else { return }
        fSmokeStarted = true
        func dump(_ tag: String) {
            // A top-level holder's own title is often empty — display comes from the
            // submenu's title, so print that.
            let titles = (NSApp.mainMenu?.items ?? [])
                .map { $0.submenu?.title ?? $0.title }
                .joined(separator: " | ")
            log(
                "F-SMOKE \(tag): ours=\(menuBar?.isInstalled ?? false) items=[\(titles)]")
        }
        func after(_ secs: Double, _ body: @escaping @MainActor () -> Void) {
            DispatchQueue.main.asyncAfter(deadline: .now() + secs) {
                MainActor.assumeIsolated(body)
            }
        }
        dump("start")
        after(1.5) { [self] in
            log("F-SMOKE toggling F on")
            menuAction("fullscreen")
            dump("after-on-sync")
            after(1.5) { [self] in
                dump("in-fullscreen")
                log("F-SMOKE toggling F off")
                menuAction("fullscreen")
                dump("after-off-sync")
                after(1.5) {
                    dump("final")
                    NSApp.terminate(nil)
                }
            }
        }
    }

    @ObservationIgnored private var fSmokeStarted = false

    /// A native menu item fired (by stable Action id) — same dispatch as the keyboard.
    /// Menu bar AND toolbar clicks both land here (mouse-driven), so it's where we mark a
    /// Fullscreen toggle as mouse-initiated (for the exit hint) and re-sync the toolbar.
    /// The pointer entered / left the export notice — hovering holds it open.
    func exportNoticeHover(_ hovering: Bool) {
        core.export_notice_hover(hovering)
        kick()
    }

    /// The export notice was clicked: show the file in Finder (a `RevealPath` effect).
    func exportNoticeClicked() {
        core.export_notice_click()
        kick()
        drainEffects()
    }

    func copyPDFText(_ text: String) {
        let pb = NSPasteboard.general
        pb.clearContents()
        toast(pb.setString(text, forType: .string) ? "Copied PDF text" : "Copy failed")
    }

    func menuAction(_ id: String) {
        if id == "copy", let text = pdfText.selectedText {
            copyPDFText(text)
            return
        }
        dispatchMenuAction(id)
    }

    /// Whether this can't be had now, as Blaze asks something. The mouse and the keys don't get past a question, but VoiceOver, Voice Control and Switch
    /// Control press a button by itself (task #446): Trash behind a question would have been about the photo that nobody is asked about.
    private func waits(for id: String) -> Bool {
        guard !MenuBar.mayAct(id, asking: isAsking) else { return false }
        log("behind a question: \(id)")
        return true
    }

    /// A button on a panel beside the photo does what it says, also while Browse's list has the keys. The same command from the menu may be about the selected rows then.
    func panelAction(_ id: String) {
        guard !waits(for: id) else { return }
        core.panel_action(id)
        kick()
        drainEffects()
        syncToolbar()
    }

    /// A button of the toolbar. It's beside the photo, so one that's about the photo works while Browse has the keys, too, and
    /// they go back to the photo with it.
    func toolbarAction(_ id: String) {
        guard !waits(for: id) else { return }
        core.browse_gives_way_to(id)
        menuAction(id)
    }

    @ObservationIgnored private var nativeFullScreen = NativeFullScreen()
    private var inNativeFullScreen: Bool {
        hostWindow.map { nativeFullScreen.isOn($0.styleMask) } ?? false
    }

    private func tellAboutNativeFullScreen() {
        let on = inNativeFullScreen
        core.set_native_fullscreen(on, on ? FullScreenShortcut.current(in: NSApp.mainMenu) : "")
    }

    /// Out of the Mac's own full screen, the window goes back to where it was when it went in (task #344). AppKit's own
    /// way out has ended by now, so this is one more step and not a fight with it.
    private func putBackAfterNativeFullScreen() {
        guard let window = hostWindow, !window.styleMask.contains(.fullScreen), !speedModeFullscreen,
            let frame = nativeFullScreen.frameToPutBack(from: window.frame)
        else { return }
        log("out of the Mac's full screen at \(window.frame), back to \(frame)")
        window.setFrame(frame, display: true)
    }

    /// The View menu's item for the Mac's own full screen says what it would do now.
    private func nameFullScreenItem() {
        FullScreenShortcut.name(
            in: NSApp.mainMenu, inFullScreen: hostWindow?.styleMask.contains(.fullScreen) ?? false)
    }

    /// The Mac's own full screen, asked for by its menu item or its shortcut (#342). From Blaze's F mode the window
    /// first becomes a window again: without a title bar it can't go there, and the menu item did nothing.
    func toggleNativeFullScreen() {
        guard let window = hostWindow, !nativeFullScreen.isMoving() else { return }
        guard speedModeFullscreen else {
            window.toggleFullScreen(nil)
            return
        }
        dispatchMenuAction("fullscreen")
        // The window gets its title bar back in this turn of the run loop. The Mac's own way in starts in the next.
        DispatchQueue.main.async { [weak self] in
            guard let self, let window = self.hostWindow, !self.speedModeFullscreen, !self.inNativeFullScreen
            else { return }
            window.toggleFullScreen(nil)
        }
    }

    /// Settings, on the tab with Quick Sort's folders.
    nonisolated static let configureSlots = "configure_slots"
    var settingsTab = SettingsTab.general

    /// Connect to Server (task #432), from the Go menu, the sidebar or an address that was typed into Browse's bar, which connects at once.
    func connectToServer(_ address: String) {
        guard !isAsking else { return }
        server.goes = { [weak self] folder in
            guard let self else { return }
            if !browse.on { browse.toggle() }
            browse.goTo(folder)
        }
        server.closed = { [weak self] in if self?.activeSheet == .server { self?.activeSheet = nil } }
        server.show(address)
        activeSheet = .server
        if !address.isEmpty { server.connect() }
    }

    private func dispatchMenuAction(_ id: String) {
        if id == "connect_server" { return connectToServer("") }
        flushExportSizeEdit()
        tellAboutNativeFullScreen()
        if id == "fullscreen" { fullscreenHintFromMouse = !inNativeFullScreen }
        if id == Self.configureSlots { settingsTab = .quickSort }
        core.menu_action(id == Self.configureSlots ? "settings" : id)
        kick()
        drainEffects()
        syncToolbar()
    }

    /// A toolbar nav/random button was pressed and **held** — begin hold-to-blaze (task #55).
    /// The initial advance runs now; `kick()` keeps the pump ticking so it blazes each frame
    /// (the tick's `held_nav()` sees the pointer hold) until `endPointerNav`. Same machinery a
    /// held Space key uses.
    func beginPointerNav(_ actionId: String) {
        guard !waits(for: actionId) else { return }
        browse.leave()
        core.begin_pointer_nav(actionId)
        kick()
        drainEffects()
    }

    /// The held toolbar button was released — stop blazing (the pump re-pauses once idle).
    func endPointerNav() {
        core.end_pointer_nav()
        kick()
        drainEffects()
    }

    // MARK: - The window toolbar (task #55)

    /// The mouse-driven toolbar (nav / view / panel affordances). AppKit, like the menu bar —
    /// its buttons fire the same Action ids through `menuAction`, and `syncToolbar` mirrors
    /// the live `MenuState` onto it. Installed once the window exists (`attachCanvas`).
    @ObservationIgnored private var toolbarController: ToolbarController?
    /// The deferred `window.toolbar` assignment has actually run — until it has, the
    /// per-drain clobber re-assert must stay its hand (it would set `window.toolbar`
    /// synchronously, re-triggering the very crash the defer avoids).
    @ObservationIgnored private var toolbarInstalled = false
    /// The window it's for.
    @ObservationIgnored private weak var toolbarWindow: NSWindow?

    func installToolbarIfNeeded() {
        guard let window = hostWindow, toolbarWindow !== window else { return }
        toolbarWindow = window
        // A new one for each window: a viewer that's closed while Settings is open may come back as another window.
        let tc = ToolbarController(model: self)
        tc.itemsChanged = { [weak self] in
            self?.syncToolbar()
            // Once the others have moved up.
            DispatchQueue.main.async { self?.findToolbarGap() }
        }
        toolbarController = tc
        // Defer the `window.toolbar =` assignment off the window-realization callstack.
        // `installToolbarIfNeeded` runs inside `attachCanvas` ← `viewDidMoveToWindow` ←
        // SwiftUI's `addSubview:` while it's still building the viewer window (and its
        // own `.toolbarBackground` toolbar surface). Setting the toolbar *there* mutates it
        // re-entrantly mid-realization and crashes in `-[NSToolbar _loadAllPlaceholderItems]`
        // (SIGTRAP). One runloop hop lands the install after the window is fully realized.
        DispatchQueue.main.async { [weak self, weak window] in
            guard let self, let window, self.toolbarWindow === window else { return }
            tc.install(on: window)
            self.toolbarInstalled = true
            self.syncToolbar()
            // Before the window is drawn, so that Browse has its width from the beginning.
            window.layoutIfNeeded()
            self.findToolbarGap()
        }
    }

    /// Where Browse ends if nobody has dragged its edge. While the toolbar isn't there, as in full screen, it stays as it was. Without a gap in the toolbar
    /// that somebody has arranged, Browse has its usual width.
    func findToolbarGap() {
        guard toolbarInstalled, let toolbar = toolbarController else { return }
        switch toolbar.gapAfterBrowse() {
        case .unknown: break
        case .none: if browse.toolbarGap != nil { browse.toolbarGap = nil }
        case .at(let gap): if abs(gap - (browse.toolbarGap ?? 0)) > 0.5 { browse.toolbarGap = gap }
        }
    }

    /// Whether there's a gap to be seen. With the toolbar hidden, a dragged edge has nothing to catch at (Fabio, 2026-12-31).
    var toolbarIsSeen: Bool { toolbarWindow?.toolbar?.isVisible ?? true }

    /// Push the live `MenuState` (+ the folder-tree visibility, which lives outside it) to the
    /// toolbar — the toolbar twin of `menuBar?.sync`. Called on `MenuStateChanged` and
    /// `PanelsChanged`, the same markers that re-sync the menu bar / panels.
    /// What showing the photo elsewhere is called: a library's photo has no file in the Finder.
    var revealTitle: String {
        core.tree_is_library() ? ApplePhotos.showTitle : "Show in Finder"
    }

    private func syncToolbar() {
        let menu = core.menu_state()
        toolbarController?.sync(
            menu,
            treeVisible: treeVisible,
            slideshowInterval: core.slideshow_interval_display().toString(),
            hasMotion: core.current_has_motion(),
            playing: core.motion_playing()
        )
        // Mirror the scale mode (8/9/0 / the View menu) onto a playing video so it fits/
        // crops like a still. Cheap; re-lays-out only on a real change.
        nativeVideo?.setScaleMode(menu.scale)
    }

    /// The last motion state pushed to the toolbar's Play-Animation button — so the pump
    /// re-syncs it only on a real change (a new item under hold-to-blaze, or playback ending
    /// on its own), not every frame.
    @ObservationIgnored private var lastHasMotion = false
    @ObservationIgnored private var lastPlaying = false

    /// Set when a Fullscreen toggle arrives via the toolbar/menu (mouse) rather than the F
    /// key — drives the one-shot "Press F to exit" hint on entering the borderless speed mode
    /// (a keyboard user who pressed F doesn't need telling). Read + cleared in `SetWindowMode`.
    @ObservationIgnored private var fullscreenHintFromMouse = false

    /// The titlebar filename, driven through SwiftUI's `.navigationTitle` (see `ContentView`).
    var windowTitleText = "Blaze Viewer"
    /// The titlebar subtitle ("N of M"), driven through SwiftUI's `.navigationSubtitle`.
    var windowSubtitleText = ""

    /// Split the core's `name (idx/n)` window title into a clean filename title + an
    /// "N of M" subtitle (the Preview-on-Tahoe unified-toolbar look). A title that doesn't
    /// carry the trailing counter (the "Blaze Viewer" empty state) just sets the title and
    /// clears the subtitle. The counter is matched only at the very end, so a filename that
    /// itself contains " (…)" isn't mis-split.
    ///
    /// ⚠ These flow through **SwiftUI** `.navigationTitle`/`.navigationSubtitle` (observed
    /// properties), NOT a direct `window.title`/`window.subtitle` write. SwiftUI owns the
    /// viewer titlebar and repaints over AppKit-side title writes on its update passes —
    /// an AppKit `window.subtitle` set gets silently cleared (and the title races back to the
    /// scene's "Blaze Viewer"). Letting SwiftUI own it makes both stick.
    private func applyWindowTitle(_ full: String) {
        if let m = Self.titleCounter.firstMatch(
            in: full, range: NSRange(full.startIndex..., in: full)),
            let nameRange = Range(m.range(at: 1), in: full),
            let idxRange = Range(m.range(at: 2), in: full),
            let nRange = Range(m.range(at: 3), in: full)
        {
            windowTitleText = String(full[nameRange])
            let idx = Self.grouped(String(full[idxRange]))
            let n = Self.grouped(String(full[nRange]))
            let count = "\(idx) of \(n)"
            // Prepend the immediate parent folder when the photo is a real on-disk file
            // ("Pictures · 2 of 147"), or the archive that it's in ("Holiday.zip · 6 of 36").
            // A library's photo has its album there ("Lake Days · 2 of 20"), unless that's the title.
            let (album, archive) = (core.album_title().toString(), core.archive_title().toString())
            let folder =
                !album.isEmpty
                ? (album == windowTitleText ? "" : album)
                : archive.isEmpty ? folderLabel(for: core.current_photo_path().toString()) : archive
            windowSubtitleText = folder.isEmpty ? count : "\(folder)  ·  \(count)"
        } else {
            windowTitleText = full
            windowSubtitleText = ""
        }
    }

    /// The immediate parent folder's display name for a photo's full path — the subtitle's
    /// folder chip. Empty for an archive entry or the empty deck (`current_photo_path()` is
    /// empty), which drops the chip and shows just the counter. RAM-only, like the filename
    /// title and proxy icon (no persisted viewing trace — privacy #2 holds).
    private func folderLabel(for path: String) -> String {
        guard !path.isEmpty else { return "" }
        return ((path as NSString).deletingLastPathComponent as NSString).lastPathComponent
    }

    /// `^(.*) \((\d+)/(\d+)\)$` — matches the `engine::title_for` format, capturing the name,
    /// the 1-based index, and the total.
    private static let titleCounter = try! NSRegularExpression(pattern: #"^(.*) \((\d+)/(\d+)\)$"#)

    /// A number string with the locale's thousands grouping ("1204" → "1,204").
    private static func grouped(_ digits: String) -> String {
        guard let value = Int(digits) else { return digits }
        return Self.groupingFormatter.string(from: NSNumber(value: value)) ?? digits
    }

    private static let groupingFormatter: NumberFormatter = {
        let f = NumberFormatter()
        f.numberStyle = .decimal
        return f
    }()

    /// Re-pull the native Help panel model after a `PanelsChanged` marker: its
    /// visibility and (when visible) its rows, flattened from the core's live keymap.
    private func refreshHelp() {
        core.help_refresh()
        let vis = core.help_visible()
        if vis != helpVisible {
            withAnimation(Layout.chromeFade) { helpVisible = vis }
        }
        guard vis else {
            // Keep the last sections so the sheet holds its size while it fades out (same
            // no-collapse rule as the corner panels); rebuilt on the next open.
            return
        }
        // The core hands rows as a flat (isHeader, text, shortcut) list; regroup into
        // sections (a header starts a new one) for the two-column section layout.
        let n = Int(core.help_row_count())
        var sections: [HelpSection] = []
        var title = ""
        var items: [HelpItem] = []
        var open = false
        var itemId = 0
        func flush() {
            if open {
                sections.append(HelpSection(id: sections.count, title: title, items: items))
            }
        }
        for i in 0..<n {
            let idx = UInt(i)
            if core.help_row_is_header(idx) {
                flush()
                title = core.help_row_text(idx).toString()
                items = []
                open = true
            } else {
                items.append(
                    HelpItem(
                        id: itemId,
                        label: core.help_row_text(idx).toString(),
                        shortcut: core.help_row_shortcut(idx).toString()
                    ))
                itemId += 1
            }
        }
        flush()
        helpSections = sections
    }

    /// Close the Help panel from its ✕ button — the same toggle the `?` key drives, so
    /// state stays in the core (and the menu checkmark follows).
    func closeHelp() {
        menuAction("help")
    }

    /// Re-pull the native Inspector after a `PanelsChanged` marker: visibility, the
    /// selected tab, and (when visible) the active tab's rows flattened by the core.
    private func refreshInspector() {
        let vis = core.inspector_visible()
        if vis != inspectorVisible {
            withAnimation(Layout.chromeFade) { inspectorVisible = vis }
        }
        guard vis else {
            // Deliberately keep the last rows: the card holds its full height while it
            // fades out. Emptying them here collapses the content to one line mid-fade —
            // the "info hides before the header" jank on Tab. They're repopulated below on
            // the next open (synchronously, before it paints), so there's no stale flash.
            sayTools()
            return
        }
        inspectorTab = Int(core.inspector_tab())
        let tabs = core.inspector_tabs().map(Int.init)
        if tabs != inspectorTabs { inspectorTabs = tabs }
        // Somebody opened the tab of the tool that was alongside: it's among the tabs again.
        if toolAlongside == inspectorTab { toolAlongside = nil }
        sayTools()
        refreshTranscript()
        refreshTool(inspectorTab)
        if let beside = alongsideShown { refreshTool(beside) }
    }

    /// Whether a tool is on screen: it's the Inspector's open tab, or the one alongside (task #351).
    func toolOnScreen(_ tool: Int) -> Bool {
        toolsLayout.shows(tool)
    }

    /// What's on screen of the tools, worked out in one place (`ToolsLayout`).
    private var toolsLayout: ToolsLayout {
        ToolsLayout(
            trial: toolsTrial, visible: inspectorVisible, tab: inspectorTab, tabs: inspectorTabs,
            asked: toolAlongside)
    }

    /// The tool that's alongside the tabs right now.
    var alongsideShown: Int? { toolsLayout.alongside }
    /// The tabs in the Inspector's bar: the file's tools without the one that's alongside.
    var tabsInBar: [Int] { toolsLayout.tabsInBar }
    /// What the header's button offers: the other tools, while none is alongside.
    var toolsToShowAlongside: [Int] { toolsLayout.offered }

    /// Show a tool below the Inspector's tabs, with the open tab left as it is. Asked for the open tab itself,
    /// another tab takes its place there.
    func showAlongside(_ tool: Int) {
        guard toolsTrial, inspectorVisible, inspectorTabs.contains(tool) else { return }
        if tool == inspectorTab {
            guard let other = inspectorTabs.first(where: { $0 != tool }) else { return }
            core.inspector_show_tab(UInt8(other))
        }
        toolAlongside = tool
        refreshInspector()
        kick()
    }

    /// The tool that's alongside is a tab again.
    func rejoinTabs() {
        guard toolAlongside != nil else { return }
        toolAlongside = nil
        refreshInspector()
        kick()
    }

    /// Tell the core which tools are on screen when it's more than the one tab. Somebody chose each of them. It
    /// takes effect with the core's next tick, so the core is only told when it's another set.
    private func sayTools() {
        let bits = toolsLayout.bits
        guard bits != toolsSaid else { return }
        toolsSaid = bits
        if bits == 0 {
            core.tools_present_one_panel()
        } else {
            core.tools_present(bits, bits)
        }
        kick()
    }

    /// One tool's rows, when the core has others for it than the ones here (task #351). The core keeps what
    /// each tool shows and says when that's something else, so rows that haven't changed aren't laid out again.
    private func refreshTool(_ tool: Int) {
        guard toolRows.indices.contains(tool) else { return }
        let which = UInt8(tool)
        guard core.tool_refresh(which) else { return }
        let n = Int(core.tool_row_count(which))
        var rows: [InspectorRow] = []
        rows.reserveCapacity(n)
        for i in 0..<n {
            let idx = UInt(i)
            // Inline heading actions (task #137) — usually none; a generation Section carries 1–2.
            var actions: [InspectorRowAction] = []
            let ac = Int(core.tool_row_action_count(which, idx))
            for j in 0..<ac {
                actions.append(
                    InspectorRowAction(
                        id: core.tool_row_action_id(which, idx, UInt(j)).toString(),
                        label: core.tool_row_action_label(which, idx, UInt(j)).toString()
                    ))
            }
            rows.append(
                InspectorRow(
                    id: i,
                    kind: Int(core.tool_row_kind(which, idx)),
                    a: core.tool_row_a(which, idx).toString(),
                    b: core.tool_row_b(which, idx).toString(),
                    actions: actions
                ))
        }
        toolRows[tool] = rows
    }

    /// Switch the Inspector to a tab from its tab bar (0 Details / 1 Text / 2 Describe).
    /// Opens it there (never toggles closed); `kick()` runs a tick so the change signals.
    func showInspectorTab(_ tab: Int) {
        core.inspector_show_tab(UInt8(tab))
        kick()
    }

    /// Re-pull Export mode's panel after a `PanelsChanged` marker.
    private func refreshExportPanel() {
        let vis = core.export_panel_visible()
        if vis != exportVisible {
            withAnimation(Layout.chromeFade) { exportVisible = vis }
        }
        guard vis else { return } // keep the last model while it fades out
        core.export_refresh()
        var sizes: [ExportSizeOption] = []
        for i in 0..<Int(core.export_size_count()) {
            let idx = UInt(i)
            sizes.append(
                ExportSizeOption(
                    code: core.export_size_code_at(idx),
                    label: core.export_size_label_at(idx).toString(),
                    enabled: core.export_size_enabled_at(idx)))
        }
        var notes: [String] = []
        for i in 0..<Int(core.export_note_count()) {
            notes.append(core.export_note_at(UInt(i)).toString())
        }
        var formats: [ExportFormatOption] = []
        for i in 0..<Int(core.export_format_count()) {
            let idx = UInt(i)
            formats.append(
                ExportFormatOption(
                    code: Int(core.export_format_code_at(idx)),
                    label: core.export_format_label_at(idx).toString()))
        }
        exportPanel = ExportPanelModel(
            name: core.export_source_name().toString(),
            frame: core.export_source_frame().toString(),
            sourceDims: core.export_source_dims().toString(),
            sourceSize: core.export_source_size().toString(),
            outputDims: core.export_output_dims().toString(),
            blocked: core.export_blocked().toString(),
            canExport: core.export_can_export(),
            format: Int(core.export_format()),
            formats: formats,
            hasQuality: core.export_has_quality(),
            quality: Int(core.export_quality()),
            qualityEnabled: core.export_quality_enabled(),
            hasLossless: core.export_has_lossless(),
            lossless: core.export_lossless(),
            pngCompression: Int(core.export_png_compression()),
            size: core.export_size(),
            sizes: sizes,
            customBy: {
                let by = core.export_size_custom_by()
                return by == UInt8.max ? -1 : Int(by)
            }(),
            customValue: core.export_size_custom_value(),
            stripMetadata: core.export_strip_metadata(),
            notes: notes,
            fileSize: core.export_file_size().toString(),
            canFlick: core.export_preview_can_flick(),
            previewSide: Int(core.export_preview_side()),
            previewResized: core.export_preview_resized(),
            previewOwnSize: core.export_preview_own_size(),
            keep: (0..<5).map { core.export_keep(UInt8($0)) },
            keepAvailable: (0..<5).map { core.export_keep_available(UInt8($0)) })
    }

    // Export panel edits: each goes to the core, which re-signals `PanelsChanged`.
    func exportSetFormat(_ code: Int) { core.export_set_format(UInt8(code)); kick() }
    func exportSetQuality(_ q: Int) { core.export_set_quality(UInt8(q)); kick() }
    func exportSetLossless(_ on: Bool) { core.export_set_lossless(on); kick() }
    func exportSetPngCompression(_ code: Int) {
        core.export_set_png_compression(UInt8(code)); kick()
    }
    func exportSetSize(_ code: UInt32) {
        exportSizeEdit = nil
        core.export_set_size(code)
        kick()
    }
    /// The Size menu's Custom: the row under it appears; the export is unchanged.
    func exportChooseCustomSize() { core.export_choose_custom_size(); kick() }
    /// The Custom row's "Resize by" (0 long edge, 1 width, 2 height, 3 percentage). The core
    /// keeps the export its size, so the field shows the new number for it.
    func exportSetSizeBy(_ by: Int) {
        core.export_set_size_by(UInt8(by))
        drainEffects() // refresh the panel first, so the field never shows the old number
        exportSizeEdit = nil
        kick()
    }

    /// The line under the Size menu while a number is typed — the size it gives this image,
    /// or the range to enter — else nil (the panel shows the export's size).
    var exportSizeEditReadout: String? {
        guard let text = exportSizeEdit, exportPanel.customBy >= 0 else { return nil }
        return core.export_custom_size_readout(UInt8(exportPanel.customBy), text).toString()
    }

    /// Enter the typed number. `false` when it's out of range: the field keeps it, to fix.
    /// An unchanged number isn't re-entered.
    @discardableResult
    func exportApplySizeEdit() -> Bool {
        guard let text = exportSizeEdit else { return true }
        let by = exportPanel.customBy
        guard by >= 0 else {
            exportSizeEdit = nil
            return true
        }
        guard let value = UInt32(text.trimmingCharacters(in: .whitespaces)) else { return false }
        if value == exportPanel.customValue {
            exportSizeEdit = nil
            return true
        }
        guard core.export_set_custom_size(UInt8(by), value) else { return false }
        drainEffects() // refresh the panel first, so the field never shows the old number
        exportSizeEdit = nil
        kick()
        return true
    }

    /// Before anything else acts on the export (Export…, a menu command, ⌘↩): enter a typed
    /// number, or drop it when it's out of range.
    func flushExportSizeEdit() {
        if !exportApplySizeEdit() { exportSizeEdit = nil }
    }

    /// Hand the keyboard back to the photo (Return in the Custom field).
    func focusPhoto() {
        exportPanelFocused = false
        if let canvas = canvasView { hostWindow?.makeFirstResponder(canvas) }
    }
    func exportSetStripMetadata(_ on: Bool) { core.export_set_strip_metadata(on); kick() }
    /// The preview's Export / Original control (0 / 1) — a rebind, both sides are resident.
    func exportSetKeep(_ kind: Int, _ on: Bool) {
        core.export_set_keep(UInt8(kind), on)
        drainEffects()
        kick()
    }

    func exportSetPreviewOwnSize(_ on: Bool) {
        core.export_set_preview_own_size(on)
        drainEffects()
        kick()
    }

    func exportSetPreviewSide(_ side: Int) {
        core.export_set_preview_side(UInt8(side))
        drainEffects()
        kick()
    }
    func closeExport() {
        flushExportSizeEdit()
        core.export_close()
        kick()
    }
    /// The panel's Export… button: the save sheet follows once the core suggests a name.
    func commitExport() {
        flushExportSizeEdit()
        core.export_commit()
        kick()
    }

    /// Close the Inspector from its ✕ button.
    func closeInspector() {
        core.inspector_close()
        kick()
    }

    /// Copy the whole active Inspector tab to the clipboard (the header ⧉ button) — routes to
    /// the core's existing per-tab copy command (details / recognized text / description),
    /// which writes the clipboard and shows the confirming toast.
    func copyInspectorTab() {
        copyTool(inspectorTab)
    }

    /// Copy all that one tool shows: each has a command of its own for it (task #351).
    func copyTool(_ tool: Int) {
        switch tool {
        case 1: panelAction("copy_text")  // Action::CopyImageText's id is "copy_text"
        case 2: panelAction("copy_description")
        case 3: copyTranscript()
        default: panelAction("copy_image_details")
        }
    }

    /// The active tab's copy tooltip / accessibility label.
    var inspectorCopyLabel: String {
        copyLabel(forTool: inspectorTab)
    }

    func copyLabel(forTool tool: Int) -> String {
        switch tool {
        case 1: return pdfText.documentText == nil ? "Copy all text" : "Copy recognized text and QR codes"
        case 2: return "Copy description"
        case 3: return "Copy transcript"
        default: return "Copy details"
        }
    }

    /// The transcript's text when it's another one, and its line about how far it is.
    private func refreshTranscript() {
        guard inspectorTab == InspectorTool.transcript || alongsideShown == InspectorTool.transcript else {
            if !transcript.paragraphs.isEmpty { transcript = Transcript() }
            if transcriptHere != nil { transcriptHere = nil }
            return
        }
        // Asked of the Transcript tool, wherever it is: the Inspector's open tab may be another (task #351).
        let version = core.tool_transcript_version()
        if version != transcript.version {
            let headings = core.transcript_headings().map { $0.as_str().toString() }
            let texts = core.transcript_paragraphs().map { $0.as_str().toString() }
            let speakers = core.transcript_speakers().map { $0.as_str().toString() }
            transcript = Transcript(
                version: version,
                paragraphs: texts.enumerated().map { i, text in
                    let speaker = Int(speakers[i * 4]).map {
                        Transcript.Speaker(
                            voice: $0, color: Int(speakers[i * 4 + 1]) ?? $0, name: speakers[i * 4 + 2],
                            named: !speakers[i * 4 + 3].isEmpty)
                    }
                    return .init(heading: headings[i * 2], time: headings[i * 2 + 1], text: text, speaker: speaker)
                })
        }
        let offer = SpeakersOffer(rawValue: core.speakers_offer()) ?? .no
        if offer != speakersOffer { speakersOffer = offer }
        let status = core.transcript_status().toString()
        if status != transcriptStatus { transcriptStatus = status }
        let done = core.transcript_progress()
        let progress = done <= 1 ? done : nil
        if progress != transcriptProgress { transcriptProgress = progress }
        let percent = core.speakers_heard()
        let heard = percent < 0 ? nil : Double(percent) / 100
        if heard != speakersHeard { speakersHeard = heard }
        let trouble = core.tool_transcript_trouble()
        if trouble != transcriptTrouble { transcriptTrouble = trouble }
        let language = core.transcription_language().toString()
        if language != speechLanguage { speechLanguage = language }
        let chosen = core.transcription_language_chosen().toString()
        if chosen != speechLanguageChosen { speechLanguageChosen = chosen }
        let parts = core.transcript_tracks().map { $0.as_str().toString() }
        let tracks = stride(from: 0, to: parts.count - 1, by: 2).map { TranscriptTrack(name: parts[$0], isShown: !parts[$0 + 1].isEmpty) }
        if tracks != transcriptTracks { transcriptTracks = tracks }
        followTranscript()
    }

    /// The sentence that's heard. With every frame while it plays, so it only says what's new.
    private func followTranscript() {
        guard toolOnScreen(InspectorTool.transcript) else { return }
        let place = Array(core.transcript_here()).map(Int.init)
        let here = place.count == 3 ? Transcript.Place(paragraph: place[0], range: NSRange(location: place[1], length: place[2] - place[1])) : nil
        if here != transcriptHere { transcriptHere = here }
    }

    /// The time of a chapter was clicked, in this tool's rows. The core knows which file they're about.
    func goToChapter(tool: Int, row: Int) {
        core.tool_go(UInt8(tool), UInt(row))
        kick()
        drainEffects()
    }

    func goInTranscript(_ paragraph: Int, _ offset: Int) {
        core.transcript_go(UInt32(paragraph), UInt32(offset))
        kick()
        drainEffects()
    }

    /// How often `text` is said, and the first places as a list.
    func findInTranscript(_ text: String) -> (total: Int, places: [TranscriptSearch.Place]) {
        let total = Int(core.transcript_find(text))
        let parts = core.transcript_places().map { $0.as_str().toString() }
        let places = stride(from: 0, to: parts.count - 4, by: 5).map {
            TranscriptSearch.Place(
                heading: parts[$0], time: parts[$0 + 1], before: parts[$0 + 2], hit: parts[$0 + 3], after: parts[$0 + 4])
        }
        return (total, places)
    }

    func goToTranscriptPlace(_ place: Int) {
        core.transcript_go_to_place(UInt(place))
        kick()
        drainEffects()
    }

    /// One of `transcriptTracks`.
    func chooseTranscriptTrack(_ track: Int) {
        transcriptChoices += 1
        core.transcript_choose(Int32(track))
        kick()
        refreshTranscript()
    }

    /// `nil`: as the file sounds.
    func chooseSpeechLanguage(_ language: SpeechLanguages.Language?) {
        guard let language, !language.isHere else { return setSpeechLanguage(language?.tag ?? "") }
        transcriptChoices += 1
        let (choice, film) = (transcriptChoices, transcriptItem)
        Task {
            // Somebody may have chosen something else since, or gone on to another film.
            guard await speech.fetch(language), choice == transcriptChoices, film == transcriptItem else { return }
            setSpeechLanguage(language.tag)
        }
    }

    private func setSpeechLanguage(_ tag: String) {
        transcriptChoices += 1
        core.transcript_choose(-1)
        core.set_transcription_language(tag)
        kick()
        refreshTranscript()
    }

    /// "22 MB"
    var speakersSize: String { "\(Int((Double(core.speakers_size()) / 1e6).rounded())) MB" }

    func toggleSpeakers() {
        core.toggle_speakers()
        kick()
        refreshTranscript()
    }

    func nameSpeaker(_ voice: Int, _ name: String) {
        core.name_speaker(UInt32(voice), name)
        kick()
        refreshTranscript()
    }

    private func copyTranscript() {
        core.transcript_copy()
        kick()
        drainEffects()
    }

    /// Re-pull the native folder tree after a `PanelsChanged` marker: visibility and (when
    /// visible) the current folder's hierarchy rows, as derived by the core.
    private func refreshTree() {
        let vis = core.tree_visible()
        if vis != treeVisible {
            withAnimation(Layout.chromeFade) { treeVisible = vis }
        }
        guard vis else {
            // Keep the last rows/path so the panel holds its height through the fade-out
            // (emptying collapses it to just the "Folders" header mid-fade). Repopulated
            // on the next reveal before it paints — no stale flash.
            return
        }
        // Other panels' news come here, too, and most of them leave the tree as it is. Setting something to what it is
        // would still have the panel drawn anew.
        let (usesFs, arrow, path) = (core.tree_uses_fs(), core.newest_arrow(), core.tree_current_path().toString())
        if usesFs != treeUsesFs { treeUsesFs = usesFs }
        if arrow != newestArrow { newestArrow = arrow }
        let version = core.tree_version()
        let news = version == 0 || version != treeVersion
        if news {
            treeVersion = version
            core.tree_refresh()
            treeRowCount = Int(core.tree_row_count())
            treeStamp &+= 1
        }
        if news || path != currentTreePath {
            // Another folder is on screen, and the rows may not know it yet. Then there's no row for it.
            let current = Int(core.tree_current_row())
            treeCurrentRow = current < 0 ? nil : current
        }
        if path != currentTreePath { currentTreePath = path }
        let keys = core.keys_of_places_stamp()
        if keys != placeKeys { placeKeys = keys }
        let reveal = core.tree_take_reveal()
        if reveal >= 0 {
            treeReveal = Int(reveal)
            treeReveals += 1
        }
    }

    /// One row of the tree. One that's gone meanwhile is empty.
    func treeRow(_ i: Int) -> FolderTreeRow {
        _ = treeStamp
        let idx = UInt(i)
        return FolderTreeRow(
            id: i,
            depth: Int(core.tree_row_depth(idx)),
            name: core.tree_row_name(idx).toString(),
            isCurrent: core.tree_row_is_current(idx),
            isUp: core.tree_row_is_up(idx),
            hasChildren: core.tree_row_has_children(idx),
            expanded: core.tree_row_expanded(idx),
            loading: core.tree_row_loading(idx),
            count: Int(core.tree_row_count_badge(idx)),
            hasTarget: core.tree_row_has_target(idx),
            isArchive: core.tree_row_is_archive(idx),
            album: Int(core.tree_row_album(idx)),
            ownAlbum: core.tree_row_own_album(idx).toString(),
            folder: core.tree_row_folder(idx).toString()
        )
    }

    /// A row to scroll to, such as a new album's, and how often there's been one.
    private(set) var treeReveal = 0
    private(set) var treeReveals = 0

    /// Changes with the Quick Sort keys, so that a menu showing them does as well. The core itself can't
    /// be observed.
    private var placeKeys: UInt64 = 0

    /// The Quick Sort keys to give a folder or an album in the panel's menu: the first row of them, with
    /// what each has now.
    func keysToGive(_ row: FolderTreeRow) -> [PlaceKey] {
        _ = placeKeys
        let album = !row.ownAlbum.isEmpty
        let its = core.key_of_place(album ? row.ownAlbum : row.folder, album)
        return quickSortSlots().prefix(10).filter { !$0.chord.isEmpty }.map { slot in
            let i = Int(slot.index)
            let other = album ? core.album_slot_title(UInt(i)).toString() : slot.displayLabel
            let taken = its != Int64(i) && !other.isEmpty
            return PlaceKey(
                slot: i, title: taken ? "\(slot.chord) (\(other))" : slot.chord, on: its == Int64(i))
        }
    }

    /// `slot` = `nil` takes its key away.
    func giveKey(_ slot: Int?, to row: FolderTreeRow) {
        let album = !row.ownAlbum.isEmpty
        core.set_key_of_place(album ? row.ownAlbum : row.folder, album, Int64(slot ?? -1))
        if !album { folderKeyNews &+= 1 }
        kick()
        drainEffects()
    }

    func copyFolderPath(_ path: String) {
        core.copy_folder_path(path)
        drainEffects()
        kick()
    }

    /// Open a folder-tree row (a name click): load its photos / re-scope the archive.
    func activateTreeRow(_ i: Int) {
        core.tree_activate(UInt(i))
        kick()
    }

    /// Open an ancestor from Thumbnails. The parent of a PDF or archive reselects that file.
    func openFolderPath(_ path: String) {
        core.open_tree_folder(path)
        kick()
    }

    /// Toggle a Finder-tree row's expansion (the chevron) — browsing only, no photo load.
    func toggleTreeRow(_ i: Int) {
        core.tree_toggle(UInt(i))
        kick()
    }

    /// Close the folder tree from its ✕ — the same toggle ⇧F drives (menu checkmark follows).
    func closeTree() {
        menuAction("folder_tree")
    }

    // MARK: - Thumbnails strip (task #83)

    /// Re-pull the strip's model after a `PanelsChanged` marker: visibility, the
    /// active left-pane tab, counts, the highlight, and any pending follow-scroll.
    private func refreshThumbs() {
        syncSelection()
        let vis = core.thumbs_visible()
        leftTab = Int(core.left_tab())
        if vis != thumbsVisible {
            withAnimation(Layout.chromeFade) { thumbsVisible = vis }
            if !vis {
                thumbImages.removeAll() // free the CGImage cache with the tab
            }
        }
        guard vis else { return }
        thumbCount = Int(core.thumb_count())
        thumbCurrent = Int(core.thumb_current())
        thumbDirty = core.thumb_dirty()
        breadcrumbPath = core.breadcrumb_path().toString()
        breadcrumbArchive = breadcrumbPath.isEmpty ? "" : core.breadcrumb_archive().toString()
        breadcrumbIsDocument = !breadcrumbPath.isEmpty && core.pdf_page_count() > 0
        let item = Int(core.thumb_scroll_item())
        if item >= 0 {
            thumbScrollItem = item
            thumbScrollGen = core.thumb_scroll_gen()
            core.take_thumb_scroll()
            thumbScrollSeq &+= 1
        }
    }

    /// Take over what's selected. Called with every change of the panels or the menus, so the check
    /// comes and goes with its photo.
    private func syncSelection() {
        let changes = core.selection_changes()
        let only = core.selection_only()
        let toggled = changes != selectionChanges
        if toggled || only != selectedOnly {
            selectionChanges = changes
            thumbItems = only ? core.thumb_items().map { Int($0) } : nil
            selectedOnly = only
            selectedCount = Int(core.selection_count())
            selectedInPanel = Int(core.selection_count_in_panel())
            selectedElsewhere = core.checked_elsewhere_words().toString()
            selectedFiles = core.selection_has_files()
            selectedWords = core.selection_words().toString()
            refreshSortSelected()
        }
        let count = core.selection_count_shown()
        let here = core.selected_here()
        guard count != selectionCountShown || here != selectedHere else { return }
        // Another photo: nothing to fade while blazing. Both at once: one after the other, the count came
        // up with the check of a photo that isn't selected, and kept it.
        let same = toggled || count != selectionCountShown
        withAnimation(same ? .snappy(duration: 0.18) : nil) {
            selectionCountShown = count
            selectedHere = here
        }
    }

    func isSelected(_ item: Int) -> Bool { core.thumb_selected(UInt(item)) }

    /// Where a photo is in the strip.
    func stripCell(_ item: Int) -> Int? {
        guard let items = thumbItems else { return item }
        var (lo, hi) = (0, items.count)
        while lo < hi {
            let mid = (lo + hi) / 2
            if items[mid] < item { lo = mid + 1 } else { hi = mid }
        }
        return lo < items.count && items[lo] == item ? lo : nil
    }

    func selectThumb(_ item: Int, through: Bool) {
        core.thumb_select(UInt(item), through)
        kick()
        drainEffects()
    }

    /// The pointer has come to the small count in the corner, or left it.
    func pointAtCount(_ on: Bool) {
        core.point_at_count(on)
        kick()
        drainEffects()
    }

    /// "Photo", "Video", "Page" or "Item": the one on screen.
    var kindHere: String { core.kind_here().toString() }

    func showOnlySelected(_ only: Bool) {
        core.show_only_selected(only)
        kick()
        drainEffects()
    }

    func sortSelected(_ slot: Int) {
        core.sort_selected(UInt8(slot))
        kick()
        drainEffects()
    }

    /// "Show Selected (⇧V)", for a tooltip.
    func withShortcut(_ title: String, _ id: String) -> String {
        let key = shortcut(id)
        return key.isEmpty ? title : "\(title) (\(key))"
    }

    /// The cell's thumb as an NSImage, built from the store's RGBA8 bytes and
    /// cached per store generation — an unchanged cell transfers nothing.
    func thumbImage(_ i: Int) -> NSImage? {
        let gen = core.thumb_gen(UInt(i))
        if gen == 0 { return nil }
        if let cached = thumbImages[i], cached.gen == gen { return cached.image }
        let w = Int(core.thumb_width(UInt(i)))
        let h = Int(core.thumb_height(UInt(i)))
        let rgba = core.thumb_rgba(UInt(i))
        guard w > 0, h > 0, rgba.len() == w * h * 4 else { return nil }
        let data = Data(bytes: UnsafeRawPointer(rgba.as_ptr()), count: rgba.len())
        guard let provider = CGDataProvider(data: data as CFData),
              let cg = CGImage(
                  width: w, height: h,
                  bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
                  space: CGColorSpace(name: CGColorSpace.sRGB)!,
                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                  provider: provider, decode: nil, shouldInterpolate: true,
                  intent: .defaultIntent)
        else { return nil }
        let image = NSImage(cgImage: cg, size: NSSize(width: w, height: h))
        thumbImages[i] = (gen, image)
        if thumbImages.count > 96 {
            // Keep the 64 nearest the pull point — the visible+overscan working set.
            let keep = Set(thumbImages.keys.sorted { abs($0 - i) < abs($1 - i) }.prefix(64))
            thumbImages = thumbImages.filter { keep.contains($0.key) }
        }
        return image
    }

    /// The door artwork — the zippered folder the card draws, and the strip's archive
    /// cells with it. Blue here to sit with Finder (Windows ships the manila one for
    /// Explorer); the choice is the core's, and this side just draws what it's handed.
    ///
    /// **Pulled once per process, never per pump.** It's a static asset: Rust decodes it
    /// once (`engine::door_artwork`), this hands over ~2.5 MiB of straight-alpha RGBA8
    /// exactly one time, and the `NSImage` lives as long as the app. A folder of forty
    /// doors transfers nothing after the first. `nil` if the asset can't be decoded — the
    /// card then degrades to text and a button rather than the door vanishing.
    ///
    /// Cropped to its content by the core, so the card's padding means what it says.
    func doorArtwork() -> NSImage? {
        // `loaded`, not `image != nil`: a failed decode must be remembered too, or every
        // frame retries it.
        if doorArtLoaded { return doorArtImage }
        doorArtLoaded = true
        doorArtImage = CoreModel.loadDoorArtwork()
        return doorArtImage
    }

    /// The artwork pull itself — `static`, so it needs no model. `--pb-door-shot` runs
    /// before there is one (it shoots the card without a core at all), and this is the one
    /// piece of it that must be the app's real asset rather than a stand-in: a stand-in
    /// would look fine while the bridge was broken.
    static func loadDoorArtwork() -> NSImage? {
        // Sized in **pixels**: the views cap the drawn size at this asset's native points for the display's scale, so it is never magnified.
        artwork(Int(door_art_width()), Int(door_art_height()), door_art_rgba())
    }

    /// The decode-error placeholder artwork (task #127) — the burning Polaroid, built once
    /// and cached for the process, exactly like `doorArtwork()`. `nil` if the asset can't
    /// decode, in which case `DecodeErrorView` falls back to its SF-symbol glyph.
    func fireArtwork() -> NSImage? {
        if fireArtLoaded { return fireArtImage }
        fireArtLoaded = true
        fireArtImage = CoreModel.loadFireArtwork()
        return fireArtImage
    }

    static func loadFireArtwork() -> NSImage? {
        artwork(Int(fire_art_width()), Int(fire_art_height()), fire_art_rgba())
    }

    /// The padlock for a locked PDF and an encrypted archive, in the same way.
    func padlockArtwork() -> NSImage? {
        if !padlockLoaded { (padlockLoaded, padlockImage) = (true, Self.loadPadlockArtwork()) }
        return padlockImage
    }

    static func loadPadlockArtwork() -> NSImage? {
        artwork(Int(padlock_art_width()), Int(padlock_art_height()), padlock_art_rgba())
    }

    /// A locked PDF's page, for under it.
    func pdfPageArtwork() -> NSImage? {
        if !pdfPageLoaded { (pdfPageLoaded, pdfPageImage) = (true, Self.loadPdfPageArtwork()) }
        return pdfPageImage
    }

    static func loadPdfPageArtwork() -> NSImage? {
        artwork(Int(pdf_page_art_width()), Int(pdf_page_art_height()), pdf_page_art_rgba())
    }

    /// Straight alpha, like `thumbImage`. Sized in pixels.
    private static func artwork(_ w: Int, _ h: Int, _ rgba: RustVec<UInt8>) -> NSImage? {
        guard w > 0, h > 0, rgba.len() == w * h * 4 else { return nil }
        let data = Data(bytes: UnsafeRawPointer(rgba.as_ptr()), count: rgba.len())
        guard let provider = CGDataProvider(data: data as CFData),
              let cg = CGImage(
                  width: w, height: h,
                  bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
                  space: CGColorSpace(name: CGColorSpace.sRGB)!,
                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                  provider: provider, decode: nil, shouldInterpolate: true,
                  intent: .defaultIntent)
        else { return nil }
        return NSImage(cgImage: cg, size: NSSize(width: w, height: h))
    }

    /// Pull the subtitle overlay if it changed (task #90). Runs every tick, so the fast
    /// path — a cue that's still on screen — must be a single `u64` read and two compares.
    ///
    /// The rect is refreshed even when the generation didn't change, because the core
    /// bumps the generation on a move as well as a repaint; the pixels are only pulled on
    /// a real change.
    private func syncSubtitle() {
        nativeVideo?.blazeDrawsSubtitles = core.draws_subtitles()
        let gen = core.subtitle_gen()
        if gen == subtitleGen { return }
        subtitleGen = gen

        let r = core.subtitle_rect()
        let w = Int(core.subtitle_width())
        let h = Int(core.subtitle_height())
        guard gen != 0, r.valid, w > 0, h > 0 else {
            if subtitleImage != nil { subtitleImage = nil }
            subtitleRect = .zero
            return
        }
        subtitleRect = CGRect(x: CGFloat(r.x), y: CGFloat(r.y), width: CGFloat(r.w), height: CGFloat(r.h))

        let rgba = core.subtitle_rgba()
        guard rgba.len() == w * h * 4 else { return }
        let data = Data(bytes: UnsafeRawPointer(rgba.as_ptr()), count: rgba.len())
        guard let provider = CGDataProvider(data: data as CFData),
              let cg = CGImage(
                  width: w, height: h,
                  bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
                  space: CGColorSpace(name: CGColorSpace.sRGB)!,
                  // Premultiplied — unlike `thumbImage`'s straight alpha. The rasterizer
                  // composites outline/shadow/background itself and emits premultiplied
                  // pixels; reading them as straight alpha halos every glyph edge.
                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                  provider: provider, decode: nil, shouldInterpolate: true,
                  intent: .defaultIntent)
        else { return }
        // Keep the original canvas pixels. SwiftUI samples these once into
        // the logical destination, even across display-scale changes.
        subtitleImage = cg
    }

    func thumbName(_ i: Int) -> String { core.thumb_name(UInt(i)).toString() }
    func thumbDay(_ i: Int) -> String { core.thumb_day(UInt(i)).toString() }
    func thumbBadge(_ i: Int) -> Int { Int(core.thumb_badge(UInt(i))) }
    /// How many photos it stands for as a burst. 0 = it isn't one.
    func thumbBurst(_ i: Int) -> Int { Int(core.thumb_burst(UInt(i))) }
    /// Whether the cell is an archive door — it draws the folder artwork instead of a
    /// thumbnail, which it has none of (task #105). Typed off the path: the strip never
    /// opens an archive to fill a cell.
    func thumbArchive(_ i: Int) -> Bool { core.thumb_archive(UInt(i)) }
    func thumbText(_ i: Int) -> Bool { core.thumb_text(UInt(i)) }
    func thumbRotation(_ i: Int) -> Int { Int(core.thumb_rotation(UInt(i))) }
    func thumbFailed(_ i: Int) -> Bool { core.thumb_failed(UInt(i)) }
    /// Only in the cloud, so its picture comes once somebody has looked at the photo.
    func thumbAway(_ i: Int) -> Bool { core.thumb_away(UInt(i)) }

    /// A cell click: absolute jump + the instant thumb-preview present.
    func thumbClick(_ i: Int) {
        browse.leave()
        core.thumb_click(UInt(i))
        kick()
    }

    /// The strip's realized-cell span → the core's demand window (fills + pinning).
    func thumbsSetViewport(_ visLo: Int, _ visHi: Int, _ overLo: Int, _ overHi: Int) {
        core.thumbs_set_viewport(
            UInt(max(0, visLo)), UInt(max(0, visHi)),
            UInt(max(0, overLo)), UInt(max(0, overHi)))
        kick()
    }

    /// The user grabbed the list — detach auto-follow until the next nav/click.
    func thumbsUserScrolled() {
        core.thumbs_user_scrolled()
    }

    /// Our follow-scroll animation for `gen` landed.
    func thumbsScrollDone(_ gen: UInt64) {
        core.thumbs_scroll_done(gen)
    }

    /// Switch the left pane's tab (the tab-bar click): 0 = Folders, 1 = Thumbnails.
    /// Rides the same actions as the keyboard (⇧F / ⇧T), so the semantics match.
    func showLeftTab(_ tab: Int) {
        if tab == 0 && leftTab != 0 {
            menuAction("folder_tree")
        } else if tab == 1 && leftTab != 1 {
            menuAction("thumbnails")
        } else if tab == 2 && leftTab != 2 {
            toggleBookContents()
        }
    }

    func closeThumbs() {
        menuAction("thumbnails")
    }

    // MARK: - Empty-state panel actions (task #54)

    /// Open File / Open Folder from the welcome surface — the same commands as the menu
    /// and the O / ⇧O keys (open state stays in the core).
    func openFile() { menuAction("open_file") }
    func openFolder() { menuAction("open_folder") }

    /// The user-facing key label for an action by id ("next", "open_file", …) — for the
    /// welcome surface's shortcut tips. A generic lookup, so new tips need no new FFI.
    func shortcut(_ id: String) -> String {
        core.action_shortcut(id).toString()
    }

    /// A toolbar button's tooltip, with the action's current key ("Next (Space) · hold to…").
    func toolbarTip(_ name: String, _ id: String) -> String {
        core.toolbar_tip(name, id).toString()
    }

    /// Right-click over the photo: ask the core for the context-menu description; the
    /// resulting ShowContextMenu effect pops it at the stashed event location.
    func contextMenu(at event: NSEvent, in view: NSView) {
        pendingContextMenuEvent = (event, view)
        core.context_menu()
        drainEffects()
        pendingContextMenuEvent = nil
    }

    @ObservationIgnored private var pendingContextMenuEvent: (NSEvent, NSView)?

    /// `CoreEffect::ShowContextMenu` — the curated per-photo popup (task #41), mirroring
    /// menu.rs `build_context_menu`. Items dispatch by the same Action ids as the menu bar.
    fileprivate func popContextMenu(
        hasImage: Bool, hasMotion: Bool, canReveal: Bool, canModifyFile: Bool, fullscreen: Bool,
        comparePinned: Bool, comparePinnedHere: Bool, canExport: Bool
    ) {
        guard hasImage, let (event, view) = pendingContextMenuEvent else { return }
        let menu = NSMenu()
        menu.autoenablesItems = false
        let add = { (id: String, title: String) in
            let item = NSMenuItem(
                title: title, action: #selector(self.contextItemFired(_:)), keyEquivalent: ""
            )
            item.target = self
            item.representedObject = id
            menu.addItem(item)
        }
        let text = core.text_presented()
        if text {
            if core.text_has_selection() { add("copy", "Copy") }
            add("select_all", "Select All")
            menu.addItem(.separator())
            let items = textMenu.items(self, forBar: false)
            items.forEach(menu.addItem)
            if !items.isEmpty { menu.addItem(.separator()) }
        } else if core.text_shows_source() == 2 {
            // The picture of a text with colour codes: the way to its text is where a text has the way to its page.
            menu.addItem(textMenu.sourceItem(on: false))
            menu.addItem(.separator())
        }
        if pdfText.hasSelection {
            add("copy_pdf_text", "Copy Text")
            menu.items.last?.keyEquivalent = "c"
            menu.addItem(.separator())
        }
        add("next", "Next")
        add("prev", "Previous")
        add("random", "Random")
        add("random_prev", "Previous Random")
        menu.addItem(.separator())
        if !text {
            add("rotate_ccw", "Rotate Left")
            add("rotate_cw", "Rotate Right")
            menu.addItem(.separator())
        }
        add("toggle_selected", selectedHere ? "Uncheck" : "Check")
        // Flicker compare (task #43): the pin item flips to its unpin reading on the
        // pinned photo; the flip appears only once a pin exists (menu-bar parity).
        if !text { add("compare_pin", comparePinnedHere ? "Unpin from Compare" : "Pin for Compare") }
        if comparePinned, !text {
            add("compare_toggle", "Compare with Pinned")
        }
        if hasMotion {
            add("play_pause", "Play/Pause")
        }
        menu.addItem(.separator())
        add("slideshow", "Start/Stop Slideshow")
        menu.addItem(.separator())
        // With nothing selected, Copy means the file.
        if !text {
            add("copy", core.pdf_page_key().valid ? "Copy Page as Image" : "Copy Image")
        } else if !core.text_has_selection() {
            add("copy", "Copy File")
        }
        let library = core.tree_is_library()
        if !library { add("copy_path", "Copy File Path") }
        add("copy_image_details", text ? "Copy Details" : "Copy Image Details")
        if !text { add("copy_text", "Copy Text from Image") }
        if !library {
            menu.addItem(.separator())
            let words = core.sums_up_a_text()
            add("describe", words ? "Summarize Text" : "Describe Image")
            if !words { add("ask_image", "Ask About Image…") }
            add("copy_description", words ? "Copy AI Summary" : "Copy AI Description")
        }
        // File group: export (task #89 — any still, incl. archive entries) and the on-disk
        // file's own actions. The separator only when the group has a row.
        if canExport || canReveal {
            menu.addItem(.separator())
        }
        if canExport {
            add("export", "Export…")
        }
        if canReveal {
            add("reveal", revealTitle)
        }
        if core.library_can_change() {
            menu.addItem(.separator())
            add("toggle_favorite", core.is_favorite_here() ? "Remove from Favorites" : "Favorite")
            add("add_to_album", "Add to Album…")
            if core.can_remove_from_album() { add("remove_from_album", "Remove from Album") }
        }
        // Quick Sort (task #136) — the mouse route to the feature, which otherwise has none.
        // **One row**, not one per slot: this menu is already eighteen items, and a flyout
        // keeps the whole feature to a single line of it. Only individual files can move.
        if canModifyFile {
            let holder = NSMenuItem(title: "Quick Sort", action: nil, keyEquivalent: "")
            let sub = NSMenu(title: "Quick Sort")
            sub.autoenablesItems = false
            for row in MenuBar.quickSortRows(
                model: self, enabled: true, target: self,
                selector: #selector(self.contextItemFired(_:))
            ) {
                sub.addItem(row)
            }
            // Same footer as the menu-bar flyout, and for the same reason: it is how the
            // feature is discovered, and a mouse user is exactly who needs the route to
            // Settings. Parity matters more than brevity here — a flyout that offers
            // "Configure Slots…" in one menu and not the other reads as a bug.
            sub.addItem(.separator())
            let configure = NSMenuItem(
                title: "Configure Slots…", action: #selector(self.contextItemFired(_:)),
                keyEquivalent: "")
            configure.target = self
            configure.representedObject = Self.configureSlots
            sub.addItem(configure)
            holder.submenu = sub
            menu.addItem(holder)
        }
        menu.addItem(.separator())
        add("fullscreen", fullscreen ? "Exit Quick Full Screen" : "Enter Quick Full Screen")
        NSMenu.popUpContextMenu(menu, with: event, for: view)
    }

    @objc private func contextItemFired(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String else { return }
        if id == "copy_pdf_text" {
            if let text = pdfText.selectedText { copyPDFText(text) }
            return
        }
        // The explicit Copy Image menu item always copies pixels.
        dispatchMenuAction(id)
    }

    /// `CoreEffect::ShowDialog` — the NS2 dialog router. About = the standard NSApplication
    /// panel (ADR-021); Confirm/Message = NSAlert sheets; Password/Loading/Scanning =
    /// SwiftUI sheets bound to the dialog state; Settings = the Settings scene. The text
    /// payload rides in `dialog_message()` (pull-after-marker). Re-delivery of the same
    /// kind updates the sheet in place (a scanning re-point, a wrong-password retry).
    private func showDialog(_ kind: String) {
        log("ShowDialog(\(kind))")
        switch kind {
        case "about":
            NSApp.activate()
            NSApp.orderFrontStandardAboutPanel(options: Self.aboutPanelOptions())
        case "settings":
            openSettingsAction?()
        case "confirm":
            presentConfirmAlert(
                core.dialog_message().toString(), toTrash: core.dialog_confirm_to_trash(), trashed: core.dialog_confirm_trashed())
        case "message":
            presentMessageAlert(core.dialog_message().toString())
        case "photos_denied", "photos_restricted":
            presentPhotosAccessAlert(denied: kind == "photos_denied")
        case "quit":
            presentQuitPrompt(core.dialog_message().toString())
        case "lose_selection":
            presentLoseSelection(core.dialog_message().toString())
        case "copy":
            if core.copy_question_stands() {
                presentCopyPrompt(core.dialog_message().toString())
            } else {
                core.dialog_dismissed()
            }
        case "password":
            dialogMessage = core.dialog_message().toString()
            passwordError = core.dialog_password_error().toString()
            passwordEntry = "" // fresh prompt or wrong-attempt retry: field starts empty
            dialogChecking = false
            activeSheet = .password
        case "go_to_page":
            pageCount = Int(core.pdf_page_count())
            pageDeck = core.page_deck()
            activeSheet = .page
        case "go_to_date":
            datesHere = core.dates_here().toString()
            pageDeck = core.page_deck()
            activeSheet = .date
        case "choose_album":
            albumChoices = readAlbumChoices()
            choosingCount = Int(core.choosing_count())
            choosingKey = core.choosing_key().toString()
            activeSheet = .album
        case "name_album":
            albumChoices = readAlbumChoices()
            renaming = core.naming().toString()
            activeSheet = .albumName
        case "rename_many":
            rename.begin()
            if renamePanel == nil { renamePanel = RenamePanel(rename: rename, over: hostWindow) }
            renamePanel?.show()
        case "name_file":
            fileToName = core.file_to_name().toString()
            activeSheet = .fileName
        case "rename_question":
            presentRenameQuestion(core.dialog_message().toString())
        case "rename_interrupted":
            presentRenameInterrupted(core.dialog_message().toString())
        case "ask_image":
            askEntry = "" // each Ask starts blank
            activeSheet = .ask
        case "loading":
            dialogMessage = core.dialog_message().toString()
            progressFraction = 0
            dialogChecking = false
            activeSheet = .loading
        case "scanning":
            dialogMessage = core.dialog_message().toString()
            scanFound = 0
            scanCurrentDir = ""
            activeSheet = .scanning
        default:
            log("ShowDialog(\(kind)) — unknown kind")
        }
    }

    /// Extras for the standard About panel, matching the egui About card's content:
    /// the git build stamp (PBBuildID from Info.plist, stamped by build-swift-host.sh)
    /// shown as "Version X.Y.Z (hash)", and a credits block with the tagline, a
    /// clickable GitHub link, and the bundled-library attribution. Name, icon,
    /// version, and copyright come from the bundle.
    ///
    /// The attribution is a licence condition, not courtesy (task #77). LGPL-2.1 §6
    /// asks for a prominent notice naming the Library plus a reference to the licence
    /// copies, and this panel prints a copyright line, so it is the work that carries
    /// it. The winit shell satisfies the same obligation in
    /// `crates/blaze-app/src/dialog.rs` (`bundled_libraries` / `LICENSE_DIR_HINT`) — keep
    /// the two in step, but **not** by copying that list: it is feature-derived for
    /// Windows and names libheif, libde265, and dav1d, none of which macOS links.
    /// `blaze-decode/build.rs` excludes macOS from libheif (HEIC decodes via Image I/O)
    /// and gates dav1d on Windows alone (AVIF likewise goes through Image I/O here),
    /// so FFmpeg is the only attributable native library in `Contents/Frameworks`.
    /// Naming any of the others would be a false attribution, which is its own
    /// defect. Verify against a real artifact before editing this list:
    /// `ls "Blaze Viewer.app/Contents/Frameworks/"`.
    private static func aboutPanelOptions() -> [NSApplication.AboutPanelOptionKey: Any] {
        var options: [NSApplication.AboutPanelOptionKey: Any] = [:]
        if let build = Bundle.main.object(forInfoDictionaryKey: "PBBuildID") as? String,
            !build.isEmpty
        {
            options[.version] = build
        }
        let center = NSMutableParagraphStyle()
        center.alignment = .center
        let credits = NSMutableAttributedString(
            string: "An ultra-fast image and video viewer\n\n",
            attributes: [
                .font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize),
                .foregroundColor: NSColor.labelColor,
                .paragraphStyle: center,
            ])
        credits.append(
            NSAttributedString(
                string: "blazeviewer.app",
                attributes: [
                    .font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize),
                    .link: URL(string: "https://blazeviewer.app")!,
                    .paragraphStyle: center,
                ]))
        // Fine print: secondary colour so it reads as attribution rather than competing
        // with the tagline. The path named here is real and staged by
        // build-swift-host.sh, which hard-fails if the LGPL text is missing.
        credits.append(
            NSAttributedString(
                string: """
                    \n\nFFmpeg \u{a9} the FFmpeg developers
                    (GNU LGPL v2.1)
                    rawloader, imagepipe, multicache \u{a9} Pedro C\u{f4}rte-Real
                    (GNU LGPL v2.1 and v3)
                    Full license texts are inside the app bundle, in \
                    Contents/Resources/licenses.
                    """,
                attributes: [
                    .font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize),
                    .foregroundColor: NSColor.secondaryLabelColor,
                    .paragraphStyle: center,
                ]))
        options[.credits] = credits
        return options
    }

    /// The delete Confirm (`ShowDialog("confirm")`), styled for Finder parity (owner
    /// request): `.critical` = the caution triangle badged with the app icon, the
    /// message's first line as the bold headline and the rest as the informative text,
    /// destructive Delete + Cancel on Esc. The answer returns via
    /// `dialog_confirm_answered` and the core runs (or forgets) the armed delete.
    ///
    /// Several files on their way to the Trash are asked about, too, but Undo brings those back.
    ///
    /// What was thrown away in this session goes for good only on a click on its button (task #412): Return and Esc both cancel that.
    private func presentConfirmAlert(_ message: String, toTrash: Bool, trashed: Bool = false) {
        if trashed {
            let alert = Self.trashedAlert(message, TrashedLine.all(core.trashed_lines().toString()))
            let cancel = alert.buttons[0]
            // Return cancels as well: made the default button, Cancel would lose Esc.
            let keys = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
                guard event.window === cancel.window, ["\r", "\u{3}"].contains(event.charactersIgnoringModifiers ?? "") else { return event }
                cancel.performClick(nil)
                return nil
            }
            return presentAlert(alert) { [weak self] response in
                if let keys { NSEvent.removeMonitor(keys) }
                guard let self else { return }
                self.core.dialog_confirm_answered(response == .alertSecondButtonReturn)
                self.kick()
                self.drainEffects()
            }
        }
        let alert = NSAlert()
        let lines = message.split(separator: "\n", maxSplits: 1)
        alert.messageText = lines.first.map(String.init) ?? message
        if lines.count > 1 {
            alert.informativeText = String(lines[1])
        }
        alert.alertStyle = toTrash ? .warning : .critical
        alert.addButton(withTitle: toTrash ? "Move to Trash" : "Delete").hasDestructiveAction = !toTrash
        alert.addButton(withTitle: "Cancel")
        presentAlert(alert) { [weak self] response in
            guard let self else { return }
            self.core.dialog_confirm_answered(response == .alertFirstButtonReturn)
            self.kick() // the delete-advance runs on the tick loop
            self.drainEffects()
        }
    }

    static func trashedAlert(_ message: String, _ items: [TrashedLine] = []) -> NSAlert {
        let alert = NSAlert()
        let lines = message.split(separator: "\n", maxSplits: 1)
        alert.messageText = lines.first.map(String.init) ?? message
        if lines.count > 1 { alert.informativeText = String(lines[1]) }
        alert.alertStyle = .critical
        if !items.isEmpty {
            let list = NSHostingView(rootView: TrashedList(lines: items))
            list.frame = NSRect(x: 0, y: 0, width: TrashedList.width, height: TrashedList.height(items.count))
            alert.accessoryView = list
        }
        // It has Esc because of its title, and then AppKit gives it no Return: the caller sees to that.
        let cancel = alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Delete Permanently").hasDestructiveAction = true
        // With full keyboard access the ring would start on the second one, and Space would press it.
        alert.layout()
        alert.window.initialFirstResponder = cancel
        return alert
    }

    // Opening a file from Browse in another program (task #411, `Elsewhere.swift`).

    /// The program that the question names.
    private var elsewhereApp: URL?

    private func syncOtherCard() {
        let seq = core.other_card_seq()
        guard seq != otherCardSeq else { return }
        otherCardSeq = seq
        let path = core.other_card_path().toString()
        guard !path.isEmpty else {
            (otherCard, otherCardPicture, otherCardFrame) = (nil, nil, .zero)
            return
        }
        otherCardUsual = Elsewhere.usual(for: (path as NSString).lastPathComponent)
        let card = try? JSONDecoder().decode(OtherCard.self, from: Data(core.other_card(otherCardUsual.name, otherCardUsual.starts).toString().utf8))
        otherCard = card
        let bytes = core.other_card_picture()
        otherCardPicture = OtherCard.picture(
            width: Int(core.other_card_picture_width()), rgba: Data(bytes: UnsafeRawPointer(bytes.as_ptr()), count: bytes.len()))
    }

    func openOtherCard() {
        elsewhereApp = otherCardUsual.app
        core.other_card_open(otherCardUsual.name, otherCardUsual.starts)
        kick()
        drainEffects()
    }

    private func askToOpenElsewhere(_ path: String) {
        let usual = Elsewhere.usual(for: (path as NSString).lastPathComponent)
        let ask = core.elsewhere_question(usual.name, usual.starts)
        guard !ask.title.toString().isEmpty else { return }
        let opens = !ask.open.toString().isEmpty
        elsewhereApp = usual.app
        presentAlert(Elsewhere.alert(ask)) { [weak self] response in
            guard let self else { return }
            core.elsewhere_answer(Elsewhere.answer(response, opens: opens), usual.starts)
            kick()
            drainEffects()
        }
    }

    /// With the very program that was named in the question.
    private func openElsewhere(_ path: String) {
        guard let app = elsewhereApp else { return }
        elsewhereApp = nil
        let file = URL(fileURLWithPath: path, isDirectory: false)
        NSWorkspace.shared.open([file], withApplicationAt: app, configuration: .init()) { [weak self] _, error in
            guard error != nil else { return }
            Task { @MainActor in self?.toast("Couldn’t open “\(file.lastPathComponent)”") }
        }
    }

    /// Esc in full screen (task #244). Return quits. Esc closes the question, so pressing it
    /// twice never quits.
    private func presentQuitPrompt(_ message: String) {
        let alert = NSAlert()
        alert.messageText = "Quit \(appName)?"
        alert.informativeText = message
        alert.addButton(withTitle: "Quit")
        alert.addButton(withTitle: "Leave Full Screen")
        alert.showsSuppressionButton = true
        alert.suppressionButton?.title = "Remember my choice"
        presentQuestion(alert) { [weak self] response in
            guard let self else { return }
            if response == .cancel {
                self.core.dialog_dismissed()
            } else {
                let remember = alert.suppressionButton?.state == .on
                self.core.dialog_quit_answered(response == .alertFirstButtonReturn, remember)
                if remember { self.escAnswersRemembered += 1 }
            }
            self.kick()
            self.drainEffects()
        }
    }

    /// Closing the window or quitting would lose what's selected (task #275), and the window asks about
    /// that now.
    func asksAboutSelection() -> Bool {
        guard core.asks_about_selection() else { return false }
        if hostWindow?.isMiniaturized == true { hostWindow?.deminiaturize(nil) }
        kick()
        drainEffects()
        return true
    }

    /// Return and Esc both go on browsing.
    private func presentLoseSelection(_ message: String) {
        let alert = NSAlert()
        alert.messageText = "Quit \(appName)?"
        alert.informativeText = message
        alert.addButton(withTitle: "Keep Browsing")
        alert.addButton(withTitle: "Quit")
        presentQuestion(alert) { [weak self] response in
            guard let self else { return }
            if response == .cancel {
                self.core.dialog_dismissed()
            } else {
                self.core.dialog_lose_selection_answered(response == .alertSecondButtonReturn)
            }
            self.kick()
            self.drainEffects()
        }
    }

    /// After copying a photo (task #107). The first line is the question. Return and Esc both
    /// keep the copy to the picture.
    private func presentCopyPrompt(_ message: String) {
        let parts = message.split(separator: "\n", maxSplits: 1).map(String.init)
        let alert = NSAlert()
        alert.messageText = parts.first ?? ""
        alert.informativeText = parts.count > 1 ? parts[1] : ""
        alert.addButton(withTitle: "Image Only")
        alert.addButton(withTitle: "Complete Original File")
        alert.showsSuppressionButton = true
        alert.suppressionButton?.title = "Remember my choice"
        presentQuestion(alert) { [weak self] response in
            guard let self else { return }
            if response == .cancel {
                self.core.dialog_dismissed()
            } else {
                let remember = alert.suppressionButton?.state == .on
                self.core.dialog_copy_answered(response == .alertSecondButtonReturn, remember)
                if remember { self.copyAnswersRemembered += 1 }
            }
            self.kick()
            self.drainEffects()
        }
    }

    /// One of many files can't be renamed (task #369), and the others wait. Esc stops, as Undo can bring back what's done.
    private func presentRenameQuestion(_ message: String) {
        let alert = question(message)
        alert.addButton(withTitle: "Skip This File")
        alert.addButton(withTitle: "Try Again")
        alert.addButton(withTitle: "Stop Renaming")
        alert.showsSuppressionButton = true
        alert.suppressionButton?.title = "Skip others with the same problem"
        presentQuestion(alert) { [weak self] response in
            guard let self else { return }
            let alike = alert.suppressionButton?.state == .on
            switch response {
            case .alertFirstButtonReturn: core.rename_answer(alike ? 1 : 0)
            case .alertSecondButtonReturn: core.rename_answer(2)
            case .alertThirdButtonReturn: core.rename_answer(3)
            default: core.dialog_dismissed()
            }
            kick()
            drainEffects()
        }
    }

    /// Blaze or the Mac had stopped in the middle of renaming. After Esc the next start asks again.
    private func presentRenameInterrupted(_ message: String) {
        let alert = question(message)
        alert.addButton(withTitle: "Put Old Names Back")
        alert.addButton(withTitle: "Finish Renaming")
        alert.addButton(withTitle: "Leave as It Is")
        presentQuestion(alert) { [weak self] response in
            guard let self else { return }
            switch response {
            case .alertFirstButtonReturn: core.rename_after_crash(0)
            case .alertSecondButtonReturn: core.rename_after_crash(1)
            case .alertThirdButtonReturn: core.rename_after_crash(2)
            default: core.dialog_dismissed()
            }
            kick()
            drainEffects()
        }
    }

    /// The first line is the question, and the rest what there is to say about it.
    private func question(_ message: String) -> NSAlert {
        let parts = message.split(separator: "\n", maxSplits: 1).map(String.init)
        let alert = NSAlert()
        alert.messageText = parts.first ?? ""
        alert.informativeText = parts.count > 1 ? parts[1] : ""
        return alert
    }

    /// "Remember my choice" makes an answer the setting. An open Settings window watches these.
    private(set) var escAnswersRemembered = 0
    private(set) var copyAnswersRemembered = 0

    /// `presentAlert` for a question without a Cancel button. An alert gives Esc only to a
    /// button of that name, so here Esc answers `.cancel`. A held Esc, which may have opened the
    /// question, doesn't close it again.
    private func presentQuestion(
        _ alert: NSAlert, completion: @escaping (NSApplication.ModalResponse) -> Void
    ) {
        let esc = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard event.keyCode == 0x35 else { return event }
            if !event.isARepeat { self?.hostWindow?.endSheet(alert.window, returnCode: .cancel) }
            return nil
        }
        // With full keyboard access the ring would start on the second button, and Space, which
        // the hand is used to pressing here, would choose it.
        alert.layout()
        alert.window.initialFirstResponder = alert.buttons.first
        presentAlert(alert) { response in
            if let esc { NSEvent.removeMonitor(esc) }
            completion(response)
        }
    }

    /// A one-button informational / error notice (`ReportError` + `ShowDialog("message")`):
    /// the egui Message dialog's native twin.
    private func presentMessageAlert(_ message: String) {
        let alert = NSAlert()
        alert.messageText = message
        alert.alertStyle = .warning
        alert.addButton(withTitle: "OK")
        presentAlert(alert) { [weak self] _ in
            guard let self else { return }
            self.core.dialog_closed()
            self.drainEffects()
        }
    }

    /// Blaze may not see the photos (task #88). Only System Settings can change that once someone
    /// has said no, and with a restriction not even that.
    private func presentPhotosAccessAlert(denied: Bool) {
        let alert = NSAlert()
        alert.messageText = "\(appName) Can’t See Your Photos"
        if denied {
            alert.informativeText =
                "To open your Photos library, turn on \(appName) in System Settings, "
                + "under Privacy & Security > Photos."
            alert.addButton(withTitle: "Open System Settings")
            alert.addButton(withTitle: "Cancel")
        } else {
            alert.informativeText = "This Mac doesn’t let apps see the Photos library."
            alert.addButton(withTitle: "OK")
        }
        presentAlert(alert) { response in
            guard denied, response == .alertFirstButtonReturn else { return }
            let page = "x-apple.systempreferences:com.apple.preference.security?Privacy_Photos"
            if let url = URL(string: page) { NSWorkspace.shared.open(url) }
        }
    }

    /// Run an alert as a window-attached sheet (app-modal fallback when no window yet),
    /// gating the key monitor while it's up so its Return/Esc aren't swallowed.
    func presentAlert(
        _ alert: NSAlert, completion: @escaping (NSApplication.ModalResponse) -> Void
    ) {
        alertUp = true
        if let window = hostWindow {
            alert.beginSheetModal(for: window) { [weak self] response in
                MainActor.assumeIsolated {
                    self?.alertUp = false
                    completion(response)
                }
            }
        } else {
            let response = alert.runModal()
            alertUp = false
            completion(response)
        }
    }

    // MARK: - Sheet actions (NS2) — each maps one user gesture to its DialogResolved entry

    /// The user dismissed the presented sheet by a path other than its buttons (the sheet
    /// binding wrote nil). The core cancels any matching in-flight op and closes.
    func userDismissedSheet() {
        log("userDismissedSheet")
        // The core knows nothing of this one.
        if activeSheet == .server { return server.close() }
        activeSheet = nil
        core.dialog_dismissed()
        drainEffects()
    }

    /// Password Unlock / Return: submit the entry; the core shows "Checking…" and re-opens
    /// the pending archive with it. The field is scrubbed immediately (RAM-only etiquette).
    func passwordSubmit() {
        let entry = passwordEntry
        passwordEntry = ""
        guard !entry.isEmpty else { return }
        core.password_submitted(entry)
        kick() // the re-open runs on this crate's worker; the pump polls it
        drainEffects()
    }

    /// Password Cancel / Esc: abandon the pending archive.
    func passwordCancel() {
        passwordEntry = ""
        core.password_cancelled()
        drainEffects()
    }

    /// Ask / ⌘Return: submit the question; the core runs it through the describe backend and
    /// shows the answer in the description panel (the CloseDialog effect dismisses the sheet).
    func askSubmit() {
        let q = askEntry.trimmingCharacters(in: .whitespacesAndNewlines)
        askEntry = ""
        guard !q.isEmpty else { return }
        core.ask_submitted(q)
        drainEffects()
    }

    /// Ask Cancel / Esc: close the prompt without asking.
    func askCancel() {
        askEntry = ""
        core.dialog_dismissed()
        drainEffects()
    }

    /// The archive "Opening…" sheet's Cancel.
    func loadingCancel() {
        core.loading_cancelled()
        drainEffects()
    }

    /// The folder "Scanning…" sheet's Cancel (stops the walk, keeps the current view).
    func scanningCancel() {
        core.scanning_cancelled()
        drainEffects()
    }

    func answerDiscNotice(_ id: UInt64, browse: Bool) {
        guard discNotice?.id == id else { return }
        discNotice = nil
        core.answer_disc_notice(id, browse)
        drainEffects()
    }

    /// The ambient scan pill's (④) Cancel — stop the walk but keep everything that already
    /// streamed in (a "Scan stopped" toast confirms). Refresh so the pill hides at once.
    func scanPillCancel() {
        core.scan_pill_cancel()
        scanPillVisible = false
        drainEffects()
    }

    /// Show a native toast (the shell renders it). Wakes the pump so it appears even from idle.
    func toast(_ msg: String) {
        core.toast(msg)
        kick()
    }

    // ── The native play hint's shell-owned fade / hover / click ──

    private func showPlayHint() {
        playHintVisible = true
        schedulePlayHintFade()
    }

    /// Main feature and next title stay available until playback or navigation.
    private func schedulePlayHintFade() {
        playHintFadeTask?.cancel()
        playHintFadeTask = nil
        guard playHintKind != 5, playHintKind != 6 else { return }
        playHintFadeTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(3))
            guard let self, !Task.isCancelled, !self.playHintHovered else { return }
            self.playHintVisible = false
        }
    }

    private func hidePlayHint() {
        playHintFadeTask?.cancel()
        playHintFadeTask = nil
        playHintVisible = false
    }

    /// Hover holds the hint open (cancels the fade); leaving restarts the 3s countdown.
    func playHintHover(_ hovering: Bool) {
        playHintHovered = hovering
        if hovering {
            playHintFadeTask?.cancel()
        } else if playHintVisible {
            schedulePlayHintFade()
        }
    }

    /// Dispatch the action shown on the hint, including continuation at the end.
    func triggerPlay() {
        hidePlayHint()
        panelAction(playHintKind == 6 ? "skip_next" : "play_pause")
    }

    // ── The "Press F to exit fullscreen" hint (task #55) ──

    /// Shown for ~6s when the borderless speed mode is entered **by mouse** (toolbar/menu) —
    /// a keyboard user who pressed the key doesn't need it. Rendered natively with the keycap
    /// pill (not a toast), so the key reads as a `⌗`-style cap; the shown key is the live
    /// primary binding (`F` by default). Driven by `SetWindowMode`.
    private(set) var fullscreenHintVisible = false
    @ObservationIgnored private var fullscreenHintTask: Task<Void, Never>?

    private func showFullscreenHint() {
        fullscreenHintVisible = true
        fullscreenHintTask?.cancel()
        fullscreenHintTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(6))
            guard let self, !Task.isCancelled else { return }
            self.fullscreenHintVisible = false
        }
    }

    private func hideFullscreenHint() {
        fullscreenHintTask?.cancel()
        fullscreenHintTask = nil
        fullscreenHintVisible = false
    }

    /// Map the core's semantic toast icon (0 = none, see `ToastIcon`) to an SF Symbol, or nil
    /// for a text-only toast.
    func toastSymbol(_ icon: Int) -> String? {
        switch icon {
        case 1: return "speaker.slash.fill"  // Mute
        case 2: return "speaker.wave.1.fill"  // Unmute
        case 3: return "photo.badge.checkmark"  // Save (rotation)
        case 4: return "arrow.uturn.backward"  // Undo
        case 5: return "trash.fill"  // Delete (permanent)
        case 6: return "trash"  // Recycle (recoverable)
        case 7: return "pin.fill"  // Pin
        case 8: return "pin.slash.fill"  // Unpin
        case 9: return "rotate.left"  // Rotate CCW
        case 10: return "rotate.right"  // Rotate CW
        case 11: return "doc.on.doc"  // Copy
        case 12: return "captions.bubble.fill"  // Captions on
        case 13: return "captions.bubble"  // Captions off
        case 14: return "speaker.wave.2.fill"  // Audio track switched
        case 15: return "speaker.slash.fill"  // Audio track switch refused
        // Quick Sort filed the photo (task #136). NOT a bin: the first cut reused the
        // recycle glyph, and a trash can on a *successful file* reads as "deleted".
        // `tray.and.arrow.down` over `folder.badge.plus` ("add a folder", the wrong verb)
        // — it carries the same into-a-container sense as the HUD's `folder-arrow-down`,
        // and it pairs with the Quick Sort tab's own tray icon. (There is no
        // `folder.badge.arrow.down` in SF Symbols; checked.)
        case 16: return "tray.and.arrow.down.fill"  // Sorted into a folder
        case 17: return "pencil"  // Renamed
        case 18: return "folder.fill.badge.plus"  // A new folder
        default: return nil  // None
        }
    }

    // MARK: - Settings (NS2 item 5)

    /// The current settings as the flat form the Settings window binds to.
    func settingsForm() -> SettingsFormFfi {
        core.settings_form()
    }

    /// The current image's containing folder ("" = nothing open / an archive entry) —
    /// the Settings window shows it, grayed, as the unpinned "Open files in" default.
    func currentImageFolder() -> String {
        let p = core.current_photo_path().toString()
        guard !p.isEmpty else { return "" }
        return (p as NSString).deletingLastPathComponent
    }

    /// "Automatically check for updates" is Sparkle's own setting, and it counts for the parts that Blaze has downloaded, too.
    func followUpdateSetting() {
        core.may_look_for_updates(Updater.shared.automaticallyChecksForUpdates)
    }

    /// A live edit from the auto-saving Settings window: fold + clamp Rust-side; the
    /// core applies + persists only when something actually changed (an unchanged form
    /// is a no-op, so the window's load echo and close-time flush cost nothing).
    func settingsEdited(_ form: SettingsFormFfi) {
        core.settings_edited(form)
        // Keep the app-wide chrome (menus, Settings window, sheets) on the chosen
        // theme too (#46) — the canvas re-reports the resulting effective appearance.
        applyAppearancePreference()
        refreshPanelOpacity()  // a live "Panel opacity" drag updates the panels at once
        refreshGlassToolbar()  // a "Transparent toolbar" flip re-chromes the window (#59)
        kick()
        drainEffects()  // → assertWindowChrome applies the glass chrome + inset
    }

    /// Pull the shared panel opacity from the core (0.5–1.0). Called on load + on settings edits.
    func refreshPanelOpacity() {
        panelOpacity = Double(core.panel_opacity()) / 100.0
    }

    /// Apply the Appearance preference (#46) to the whole app: forced Light/Dark set
    /// an `NSApp.appearance` override (so native chrome matches the HUD); System
    /// clears it, letting the OS theme through. The canvas's
    /// `viewDidChangeEffectiveAppearance` then reports the resulting effective theme
    /// back to the core, which keeps `Appearance: System` resolving live.
    func applyAppearancePreference() {
        // Effective, not the raw saved form: a `--theme` launch override (task #78) must
        // wear from the first frame. An explicit Settings change clears the override
        // core-side, so the dialog keeps working; `settings_form()` stays raw for editing.
        switch core.effective_appearance() {
        case 1: NSApp.appearance = NSAppearance(named: .aqua)
        case 2: NSApp.appearance = NSAppearance(named: .darkAqua)
        default: NSApp.appearance = nil
        }
    }

    /// The effective light/dark appearance changed (OS switch, or our own override
    /// landing) — the core re-resolves the preference and re-themes on a real flip.
    func osThemeChanged(dark: Bool) {
        core.os_theme_changed(dark)
        drainEffects()
    }

    /// The Settings window closed (⌘W / traffic light / Esc). Edits were already
    /// applied live; this clears the core's dialog-open state and drops the
    /// Shortcuts draft.
    func settingsClosed() {
        core.settings_closed()
        drainEffects()
    }

    // MARK: - The Shortcuts editor (NS2.6) — thin wrappers over the Rust draft

    struct ShortcutCommand: Identifiable {
        let id: String
        let label: String
        /// The menu bar's own ⌘-accelerator ("" = none) — shown as a read-only hint;
        /// it lives in the menu, not the keymap, so the editor can't rebind it.
        let menuChord: String
    }

    struct ShortcutGroup: Identifiable {
        let title: String
        let commands: [ShortcutCommand]
        var id: String { title }
    }

    /// One Quick Sort slot as the settings pane edits it (task #136).
    struct QuickSortSlotItem: Identifiable, Equatable {
        /// 0-based; the user-facing number is `index + 1`.
        let index: Int
        var folder: String
        var label: String
        /// `true` = Copy, `false` = Move. A Bool rather than the raw mode byte because the
        /// row draws it as one toggle.
        var copies: Bool
        /// The chord this slot currently answers to ("" = unbound). Read-only here — it is
        /// edited in Shortcuts, which is the one place bindings live.
        let chord: String
        var id: Int { index }

        /// What the pill would say: the user's label, else the folder's own name. Mirrors
        /// `QuickSortSlot::display_label` so the pane shows exactly what a press will.
        var displayLabel: String {
            let trimmed = label.trimmingCharacters(in: .whitespaces)
            if !trimmed.isEmpty { return trimmed }
            return folder.isEmpty ? "" : (folder as NSString).lastPathComponent
        }
    }

    /// Begin editing (draft = the live keymap). Called when the Settings window opens.
    // ---- Subtitle controls in Video settings (task #90.4) ----------------------------------
    //
    // Its own pull/push pair, deliberately not folded into the 37-field settings form —
    // the live preview needs the DRAFT style every slider tick, and it debounces on its
    // own schedule. See `VideoPane`.

    func subtitleStyleForm() -> SubtitleStyleFfi {
        core.subtitle_style_form()
    }

    func subtitleStyleEdited(_ form: SubtitleStyleFfi) {
        core.subtitle_style_edited(form)
    }

    /// "Always show forced subtitles" (task #99) — behaviour, so it rides its own pair
    /// rather than `SubtitleStyleFfi` (which drives the preview swatch). No debounce: one
    /// click, one write, and Rust hard no-ops when the value is unchanged.
    func forcedSubtitles() -> Bool {
        core.forced_subtitles()
    }

    func setForcedSubtitles(_ on: Bool) {
        core.set_forced_subtitles(on)
    }

    /// The same way, for what's said where there are no subtitles. `nil`: this Mac has no engine for it.
    func automaticTranscription() -> Bool? {
        core.transcription_offered() ? core.automatic_transcription() : nil
    }

    func setAutomaticTranscription(_ on: Bool) {
        core.set_automatic_transcription(on)
        kick()
        drainEffects()
    }

    /// The preview swatch as an `NSImage`, drawn by Rust with the **same** rasterizer and
    /// placement math the real overlay uses — so it cannot drift from what a film shows.
    ///
    /// `nil` while the font system is still building (261 ms, on a worker): the pane shows
    /// a spinner rather than an empty frame that reads as "the preview is broken".
    ///
    /// `w`/`h` are **physical pixels**. Rasterizing at a logical size and letting the layer
    /// scale it up is what makes text blurry, and this project's known sharp edge is
    /// exactly that (a 1× ultrawide beside 2× Studios).
    func subtitlePreviewImage(_ form: SubtitleStyleFfi, _ w: Int, _ h: Int) -> NSImage? {
        guard w > 0, h > 0 else { return nil }
        let rgba = core.subtitle_preview_rgba(form, UInt32(w), UInt32(h))
        guard rgba.len() == w * h * 4 else { return nil }
        let data = Data(bytes: UnsafeRawPointer(rgba.as_ptr()), count: rgba.len())
        guard let provider = CGDataProvider(data: data as CFData),
              let cg = CGImage(
                  width: w, height: h,
                  bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4,
                  space: CGColorSpace(name: CGColorSpace.sRGB)!,
                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                  provider: provider, decode: nil, shouldInterpolate: false,
                  intent: .defaultIntent)
        else { return nil }
        return NSImage(cgImage: cg, size: NSSize(width: w, height: h))
    }

    /// The curated font list the picker offers. Indexed accessors rather than a
    /// `Vec<String>`, which does not cross back to Swift.
    func subtitleFontChoices() -> [String] {
        (0..<Int(subtitle_font_count())).map { subtitle_font_name(UInt($0)).toString() }
    }

    /// Has the font system landed? Also *starts* it, so opening the Video tab spends
    /// the 261 ms while the user reads the pane rather than on a film's first cue.
    func subtitlePreviewReady() -> Bool {
        core.subtitle_preview_ready()
    }

    // MARK: - Quick Sort (task #136)

    /// Every configured-or-not slot, in slot order — what the Quick Sort pane opens on.
    /// Pulled through indexed accessors (a `Vec` of Rust structs carrying Strings does not
    /// cross back to Swift); `SLOT_COUNT` reads on open is nothing.
    func quickSortSlots() -> [QuickSortSlotItem] {
        (0..<Int(quick_sort_slot_count())).map { i in
            QuickSortSlotItem(
                index: i,
                folder: core.quick_sort_slot_folder(UInt(i)).toString(),
                label: core.quick_sort_slot_label(UInt(i)).toString(),
                copies: core.quick_sort_slot_mode(UInt(i)) == 1,
                chord: core.quick_sort_slot_chord(UInt(i)).toString()
            )
        }
    }

    /// Push one edited slot. The core diffs and no-ops when unchanged, so the pane may call
    /// this freely (including on its own load echo) without touching the disk.
    func quickSortSetSlot(_ slot: QuickSortSlotItem) {
        core.quick_sort_set_slot(
            UInt(slot.index), slot.folder, slot.label, slot.copies ? 1 : 0)
        refreshSortSelected()
    }

    private func refreshSortSelected() {
        let title = core.sort_selected_title(true).toString()
        if sortSelectedButton != title { sortSelectedButton = title }
    }

    /// Settings ▸ Quick Sort ▸ Clear All — empties every destination in one action.
    func quickSortClearAll() {
        core.quick_sort_clear_all()
        refreshSortSelected()
    }

    /// One row of the File ▸ Quick Sort flyout (and its context-menu twin).
    struct QuickSortMenuRow: Identifiable {
        /// The keymap/menu Action id (`quick_sort_3`) — the same string the keyboard
        /// dispatches, so a menu-invoked sort is byte-for-byte the same operation.
        let actionId: String
        /// From 0.
        let slot: Int
        /// "Move to Portraits" / "Copy to Keepers". The **verb is in the title** because
        /// this is the only surface where the Move/Copy distinction is visible at the
        /// moment you act — the toast pill can't show it and the picker is in Settings.
        let title: String
        /// The chord this slot answers to, for the right-aligned badge ("" = unbound).
        let badge: String
        var id: String { actionId }
    }

    /// The configured slots as menu rows, in slot order. Unconfigured slots are omitted —
    /// sixteen "Slot 12 (unset)" rows would be noise, and the flyout's own
    /// "Configure Slots…" footer is the route to setting one up.
    func quickSortMenuRows() -> [QuickSortMenuRow] {
        if core.library_can_change() {
            // In a photo library the same keys add to albums.
            return quickSortSlots().compactMap { slot in
                let album = core.album_slot_title(UInt(slot.index)).toString()
                guard !album.isEmpty else { return nil }
                return QuickSortMenuRow(
                    actionId: "quick_sort_\(slot.index + 1)", slot: Int(slot.index),
                    title: "Add to \(album)", badge: slot.chord)
            }
        }
        return quickSortSlots()
            .filter { !$0.folder.isEmpty }
            .map { slot in
                QuickSortMenuRow(
                    actionId: "quick_sort_\(slot.index + 1)",
                    slot: Int(slot.index),
                    title: (slot.copies ? "Copy to " : "Move to ") + slot.displayLabel,
                    badge: slot.chord
                )
            }
    }

    func keymapBeginEdit() {
        core.keymap_begin_edit()
    }

    /// The editor's sections/rows — the shared `EDITOR_GROUPS` shape, same as egui's.
    func keymapGroups() -> [ShortcutGroup] {
        (0..<Int(core.keymap_group_count())).map { g in
            ShortcutGroup(
                title: core.keymap_group_title(UInt(g)).toString(),
                commands: (0..<Int(core.keymap_group_len(UInt(g)))).map { i in
                    let id = core.keymap_action_id(UInt(g), UInt(i)).toString()
                    return ShortcutCommand(
                        id: id,
                        label: core.keymap_action_label(UInt(g), UInt(i)).toString(),
                        menuChord: core.keymap_menu_chord(id).toString()
                    )
                }
            )
        }
    }

    /// The chord glyphs in a slot ("" = unbound), from the draft.
    func keymapSlotDisplay(id: String, slot: Int) -> String {
        core.keymap_slot_display(id, UInt(slot)).toString()
    }

    /// A menu item's shortcut badge right now ("" = none). Context-aware, unlike
    /// `keymapSlotDisplay`: over a live video Next shows ⇧Space and Play/Pause shows
    /// Space (task #142).
    func menuHintDisplay(id: String, spaceTogglesVideo: Bool) -> String {
        core.menu_hint_display(id, spaceTogglesVideo).toString()
    }

    /// A captured chord. False = the keymap can't express that key (stay armed).
    func keymapCapture(
        id: String, slot: Int, key: String, ctrl: Bool, shift: Bool, alt: Bool, logo: Bool
    ) -> Bool {
        core.keymap_capture(id, UInt(slot), key, ctrl, shift, alt, logo)
    }

    /// The transient "Moved ⌘C from Copy Image" note from the last capture ("" = none).
    func keymapNote() -> String {
        core.keymap_last_note().toString()
    }

    func keymapClear(id: String, slot: Int) {
        core.keymap_clear_slot(id, UInt(slot))
    }

    func keymapResetDefaults() {
        core.keymap_reset_defaults()
    }

    /// Commit the draft live (auto-save): apply + persist if a binding actually changed,
    /// and re-label the menu bar's shortcut badges to match. Called after each editor
    /// gesture (capture / clear / reset).
    func keymapCommit() {
        core.keymap_commit()
        drainEffects()
        menuBar?.refreshShortcutBadges()
    }

    /// Open dropped / Finder-opened paths (multi-select aware — the launch policy classifies).
    func openPaths(_ paths: [String]) {
        guard !paths.isEmpty else { return }
        // Take focus. A drag-drop or Finder "Open With" targets Blaze Viewer, but macOS does
        // NOT auto-activate a background app that only receives a drag/open — so without
        // this the user lands on an unfocused window and has to click before interacting.
        // Bring ourselves forward + make the window key; a no-op when already active (the
        // in-app picker path). `hostWindow` is nil only on a cold pre-window launch, where
        // applicationDidFinishLaunching already activates.
        NSApp.activate()
        hostWindow?.makeKeyAndOrderFront(nil)
        let vec = RustVec<RustString>()
        for p in paths {
            vec.push(value: RustString(p))
        }
        core.open_paths(vec)
        log("open_paths(\(paths.count): \(paths.first ?? ""))")
        kick() // the scan/open worker needs the pump polling
        drainEffects()
    }

    // MARK: - The frame pump (NS1 item 7)

    /// One frame of the engine loop, fired by the display link each refresh while running:
    /// tick (held-key pacing, slideshow, prefetch pump, animation, worker polls) → drain →
    /// re-decide the pacing. The winit `about_to_wait` equivalent.
    func pump() {
        // Pull-based size guard: heal any missed/mistimed AppKit size or scale callback
        // BEFORE ticking, so a frame is never rendered — or left composited — at a stale
        // surface size (a no-op compare on the overwhelmingly common path).
        canvasView?.reconcileSizeIfNeeded()
        if canvasEDR.pending, let layer = canvasLayer {
            configureEDR(on: layer, surfaceReset: false)
        }
        core.tick()
        drainEffects()
        textFile?.follow()
        // Browse goes with the photo while a key is held. No refresh comes then, and this costs three numbers.
        browse.followTick()
        // Reconcile the native video against the core's authority: if we hold a player the
        // core no longer has (a torn-down/replaced session whose StopVideo we somehow
        // missed), tear it down now — so a stale video can never keep playing behind a new
        // item. Cheap: one u64 read per tick.
        if let nv = nativeVideo, nv.sessionId != core.native_video_session_id() {
            nv.stop()
            nativeVideo = nil
        }
        // Same self-heal for the sample-buffer presenter (also a Native-proxy backend,
        // so it shares the core's native-video session authority).
        if let sbv = sampleBufferVideo, sbv.sessionId != core.native_video_session_id() {
            sbv.stop()
            sampleBufferVideo = nil
        }
        // Export's rendered preview can appear or disappear without a page change.
        // The panel may already be closed when the original becomes visible again.
        let previewCoversPage = core.export_preview_covering()
        let textTab = toolOnScreen(InspectorTool.text)
        switch pdfVisibility.update(covered: previewCoversPage, textTab: textTab) {
        case .none: break
        case .refresh: pdfText.update(core)
        case .immediate: pdfText.update(core, immediate: true)
        }
        // Track the view transform: zoom/pan/rotation/scale-mode changes reach the video
        // layer here (they only touch the core's `view`, never a menu/effect). Cheap —
        // `relayout()` re-applies only when the placement actually changed.
        pdfText.relayout(self)
        nativeVideo?.relayout()
        sampleBufferVideo?.relayout()
        // Keep the canvas and the video container on the current letterbox color (theme
        // switch / Settings edit) — repaint only on a real change.
        let lb = core.effective_letterbox_rgb()
        if let canvasView, lb != lastLetterbox {
            lastLetterbox = lb
            canvasView.setLetterbox(videoLetterboxCGColor)
        }
        // Refresh the shown progress sheet from the Rust-side handles (a cheap read; the
        // pump is already running while a scan/open worker is in flight).
        if activeSheet == .loading || activeSheet == .scanning {
            let p = core.dialog_progress()
            progressFraction = Double(p.fraction)
            scanFound = Int(p.found)
            scanCurrentDir = p.current_dir.toString()
        }
        // The ambient scan pill (④): mirror the in-flight walk's live progress. Cheap reads
        // off the worker handle; `scanPillVisible` gates them (false when no scan is running).
        let noticeID = core.disc_notice_id()
        if noticeID != (discNotice?.id ?? 0) {
            discNotice = noticeID == 0 ? nil : (noticeID, core.disc_notice_reason().toString())
        }
        let pillVisible = core.scan_pill_visible()
        if pillVisible {
            scanPillName = core.scan_pill_name().toString()
            scanPillOpening = core.scan_pill_opening()
            scanPillFound = Int(core.scan_pill_found())
            scanPillCurrent = core.scan_pill_current().toString()
        }
        if pillVisible != scanPillVisible {
            scanPillVisible = pillVisible
        }
        // The unified native toast — mirror the core's transient toast (cheap reads; the
        // core keeps the pump ticking while one is live, then expires it).
        let toastVis = core.toast_visible()
        if toastVis {
            toastMessage = core.toast_message().toString()
            toastIcon = Int(core.toast_icon())
            toastSeq = core.toast_seq()
        }
        if toastVis != toastVisible {
            toastVisible = toastVis
        }
        let noticeVis = core.export_notice_visible()
        if noticeVis {
            let seq = core.export_notice_seq()
            if seq != exportNoticeSeq {
                exportNoticeMessage = core.export_notice_message().toString()
                exportNoticeUndoes = core.export_notice_undoes()
                exportNoticeSeq = seq
            }
        }
        if noticeVis != exportNoticeVisible {
            exportNoticeVisible = noticeVis
        }
        // Export mode's preview covers a paused native video, which sits above Metal.
        canvasView?.setVideoCovered(previewCoversPage)
        let card = SongCard(
            core.song_card().map { $0.as_str().toString() },
            height: CGFloat(core.song_card_height()), bottom: CGFloat(core.song_card_bottom())
        )
        if card != songCard { songCard = card }
        let notes = core.module_notes()
        if notes.key == 0 {
            if moduleNotes != nil { (moduleNotes, moduleRowsKey) = (nil, 0) }
        } else {
            if notes.key != moduleRowsKey {
                moduleRowsKey = notes.key
                let shown = ModuleNotes(
                    notes, count: Int(core.module_row_numbers().len()), channels: Array(core.module_channels()),
                    lines: core.module_card_lines().map { $0.as_str().toString() })
                if shown != moduleNotes { moduleNotes = shown }
                moduleRows = zip(core.module_row_numbers(), core.module_row_text()).map {
                    NoteRow(number: $0 < 0 ? nil : Int($0), text: $1.as_str().toString())
                }
                noteRows?.show(moduleRows)
            } else if let shown = moduleNotes, !shown.isAt(notes) {
                moduleNotes = ModuleNotes(
                    notes, count: Int(core.module_row_numbers().len()), channels: Array(core.module_channels()),
                    lines: core.module_card_lines().map { $0.as_str().toString() })
            }
            let levels = Array(core.module_levels())
            if levels != moduleLevels {
                moduleLevels = levels
                levelBars?.show(levels)
            }
        }
        followTranscript()
        let place = Array(core.song_words_place()).map { CGFloat($0) }
        let words = place.count == 3
            ? SongWords(text: core.song_words().toString(), height: place[0], bottom: place[1], font: place[2]) : nil
        if words != songWords { songWords = words }
        let waveFrame = core.waveform_frame()
        let picture = core.spectrogram_key()
        if picture != spectrogram?.key ?? 0 {
            spectrogram = picture == 0 ? nil : Spectrogram(
                key: picture, pixels: Array(core.spectrogram_pixels()),
                rows: Int(core.spectrogram_rows()))
        }
        let wave = waveFrame.valid ? Waveform(
            key: core.waveform_key(), colored: waveFrame.colored, spectrogram: spectrogram,
            size: CGSize(width: Double(waveFrame.width), height: Double(waveFrame.height)),
            bottom: CGFloat(waveFrame.bottom),
            title: PlayingTitle(core.playing_title().map { $0.as_str().toString() }),
            titleBottom: CGFloat(waveFrame.title_bottom), overCover: waveFrame.over_cover
        ) : nil
        if wave != waveform { waveform = wave }
        let view = followWaveform()
        let tools = waveFrame.valid ? WaveformTools(
            buttons: view.buttons, zoomed: view.zoomed, closer: view.closer, beside: view.beside,
            stacked: view.stacked, back: core.waveform_back().toString(), backBeside: view.back_beside) : nil
        if tools != waveformTools { waveformTools = tools }
        // The native one-line info readout.
        let infoVis = core.info_line_visible()
        if infoVis {
            // Setting one draws what shows it again, the same value or not.
            func say<T: Equatable>(_ new: T, _ at: ReferenceWritableKeyPath<CoreModel, T>) {
                if self[keyPath: at] != new { self[keyPath: at] = new }
            }
            say(core.info_line_text().toString(), \.infoLineText)
            say(core.info_line_codec().toString(), \.infoLineCodec)
            say(core.info_line_is_live(), \.infoLineIsLive)
            say(core.info_line_is_shared(), \.infoLineIsShared)
            say(core.info_line_is_animated(), \.infoLineIsAnimated)
            say(core.info_line_is_video(), \.infoLineIsVideo)
            say(core.info_line_is_audio(), \.infoLineIsAudio)
            say(Int(core.info_line_align()), \.infoLineAlign)
        }
        let passing = core.date_passing().toString()
        if !passing.isEmpty {
            if !datePassingVisible {
                // It's just coming up. That's when the settings of the Mac and of Blaze are looked at.
                let style = PassingDateFormat.Style(rawValue: Int(core.date_passing_style()))
                datePassingFormat = PassingDateFormat(style ?? .system)
                datePassingStamp = ""
                infoLineAlign = Int(core.info_line_align())
            }
            if passing != datePassingStamp {
                datePassingStamp = passing
                if let written = datePassingFormat.write(passing) {
                    datePassing = written
                } else {
                    datePassing.isKnown = false  // a photo without a date among others
                }
            }
        }
        if passing.isEmpty == datePassingVisible {
            withAnimation(Layout.chromeFade) { datePassingVisible = !passing.isEmpty }
        }
        if infoVis != infoLineVisible {
            // Its own explicit fade (was only fading as a side effect of the toast's
            // `toastBottomInset` animation) — so it matches the panels and stays smooth
            // even when nothing else on screen moves.
            withAnimation(Layout.chromeFade) { infoLineVisible = infoVis }
        }
        // Session-backed video (task #84 §8): the FFmpeg fallback renders through the
        // wgpu canvas and has no AVPlayer observer, so the pump reads its scrubber
        // state each tick (cheap FFI; the link is alive whenever a session is active).
        // A Live Photo can use the same decoder and audio clock without owning
        // a timeline, track menus or system media controls. Keep sampling below.
        let hasVideo = videoShowing
        let sessionVideo = hasVideo && core.video_session_active()
        if sessionVideo != sessionVideoActive {
            sessionVideoActive = sessionVideo
            if sessionVideo { resetVideoControls() } // fresh clip — scrubber starts at 0
        }
        if sessionVideo { updateSessionVideoProgress() }
        // Session-video audio clock (task #84 §7): ~4 Hz played-position samples to
        // the core — the session's master clock while audio plays — plus a
        // scheduling top-up safety net (completion callbacks are the primary driver).
        if let sa = sessionAudio, let sample = sa.pollClock(at: CACurrentMediaTime()) {
            if sa.length > 0 { core.song_length(sa.sessionId, sa.length) }
            if sa.endedEarly, sample.state == 4 { core.song_ended_early(sa.sessionId) }
            core.video_audio_clock(
                sa.sessionId, sample.state, sample.positionSecs, sample.latencySecs ?? -1, sa.heardSpeed)
            // It may have stopped to wait for the file, or go at another speed now.
            if waveform != nil { followWaveform() }
        }
        // The core keeps the entire info line visible through playback-bar
        // interaction. Pinning only this inner row would lose its parent.
        let controls = infoVis && hasVideo
        let showsPause = hasVideo && core.video_shows_pause()
        if movieShowsPause != showsPause { movieShowsPause = showsPause }
        // Remote controls outlive the info bar. Use the proxy's current transport
        // state on native playback, even between AVPlayer's scrubber updates.
        #if !BLAZE_MOVIE_LAB
        mediaPlayback.update(
            session: hasVideo ? core.media_session_id() : 0,
            playing: sessionVideo ? videoPlaying : (hasVideo && core.video_session_playing()),
            song: hasVideo && core.song_showing()
        )
        #endif
        displayAwake.set(core.wants_display_awake())
        if controls != videoControlsVisible {
            if !controls { core.set_movie_bar_bounds(0, 0, 0) }
            withAnimation(Layout.chromeFade) { videoControlsVisible = controls }
        }
        // The picker button fills its icon when subtitles are on, so it has to be observable
        // state (a computed property calling into the core would never re-render) — the same
        // shape as `videoPlaying` above.
        if controls {
            let song = core.song_showing()
            if songPlaying != song { songPlaying = song }
            let known = core.subtitle_tracks_known()
            if movieTracksKnown != known { movieTracksKnown = known }
            let level = core.movie_level()
            if movieLevel != level { movieLevel = level }
            let speed = core.playback_speed()
            if playbackSpeed != speed { playbackSpeed = speed }
            let titles = core.disc_menu_id() != 0
            if hasTitlePicker != titles { hasTitlePicker = titles }
            let others = core.thumb_count() > 1
            if hasOtherItems != others { hasOtherItems = others }
            let session = core.video_controls_session_id()
            if movieSession != session { movieSession = session }
            let on = core.subtitles_on()
            if on != subtitlesOn { subtitlesOn = on }
            let offers = song && core.offers_song_words()
            if offers != offersSongWords { offersSongWords = offers }
        }
        syncSubtitle()
        // The native play hint: kind 0 = playing / a still (hide), 1/2 = a motion item, 4 = a 3D
        // model ready to spin. A seq bump is the "fresh motion item — flash it" trigger.
        let phKind = Int(core.play_hint_kind())
        let phSeq = core.play_hint_seq()
        if phKind == 0 {
            // Hide — but DON'T zero playHintKind: the icon must stay put while the pill fades
            // out (clicking a Live Photo flips kind 1→0, and livephoto/play.fill differ in
            // width, which shifted the layout mid-fade).
            if playHintVisible { hidePlayHint() }
        } else {
            if phKind != playHintKind {
                if playHintKind == 5 || playHintKind == 6 { hidePlayHint() }
                playHintKind = phKind
            }
            if phSeq != playHintSeq || ((phKind == 5 || phKind == 6) && !playHintVisible) {
                if phKind == 7 {
                    let episodes = core.disc_episode_count()
                    browseTitlesLabel = episodes > 0 ? "Browse \(episodes) episodes" : "Browse titles"
                }
                playHintSeq = phSeq
                showPlayHint()
            }
        }
        // The archive door card. Pulled here rather than on a `PanelsChanged` marker
        // because it tracks the item **actually on screen** — which lands from the decode
        // pool, on no marker at all — and blazing a folder of archives has to re-name the
        // card each time one settles. Compare-then-assign: an unchanged door must not
        // re-render every tick at 120 Hz.
        let door = core.door_card()
        if door.visible {
            let name = door.name.toString()
            let format = door.format.toString()
            let shortcut = door.shortcut.toString()
            if name != doorName { doorName = name }
            if format != doorFormat { doorFormat = format }
            if shortcut != doorShortcut { doorShortcut = shortcut }
            let contents = DoorContents(core.door_contents().map { $0.as_str().toString() }, locked: core.door_locked())
            if contents != doorContents { doorContents = contents }
        }
        // A ZIP's FILE_ID.DIZ comes with the names, in this same step, so that the card changes once. One number says whether it's another: a
        // card that stays is asked nothing more, and archives that fly by have none.
        let diz = door.visible ? door.diz : 0
        if diz != doorDizID {
            doorDizID = diz
            doorDiz = diz == 0 ? nil : DoorDiz(
                width: Int(core.door_diz_width()), height: Int(core.door_diz_height()), rgba: core.door_diz_rgba(),
                text: core.door_diz_text().toString())
        }
        // There at once and gone at once, like the photo it stands in for. It faded as the panels do, 0.2 s each way: while blazing it was never quite there, and it lay over the
        // next photo for a dozen frames (the owner, 2026-12-31).
        if door.visible != doorVisible { doorVisible = door.visible }
        syncOtherCard()
        if core.text_presented() != textVisible {
            textVisible.toggle()
            // A text can't be rotated, and that shows in both.
            menuBar?.sync(core.menu_state())
            syncToolbar()
        }
        let sides = FileSides(core.text_sides())
        if sides != fileSides { fileSides = sides }
        let seq = core.book_contents_seq()
        if seq != bookContentsSeq {
            let (was, now) = (bookContentsSeq, seq == 0 ? nil : try? JSONDecoder().decode(BookContents.self, from: Data(core.book_contents().toString().utf8)))
            bookContentsSeq = seq
            // It comes and goes as the other two do.
            if was == 0 || seq == 0 { withAnimation(Layout.chromeFade) { bookContents = now } } else { bookContents = now }
        }
        let hasContents = core.book_has_contents()
        if hasContents != bookHasContents { bookHasContents = hasContents }
        let ways = core.book_photo_ways().toString()
        if ways != bookWaysSaid {
            bookWaysSaid = ways
            bookWays = try? JSONDecoder().decode(BookWays.What.self, from: Data(ways.utf8))
        }
        let page = core.text_page_number()
        if page != textPageNumber {
            textPageNumber = page
            if page == 0 { text.markdown?.follow() } // it's off the screen, and nothing more is read for it
        }
        // The decode-failure placeholder (task #127): also content, pulled here for the same
        // reason as the door card — it tracks the item actually on screen (which lands from
        // the decode pool on no marker). Compare-then-assign so an unchanged state doesn't
        // re-render at 120 Hz.
        let decodeErr = core.current_decode_error().toString()
        let name = decodeErr.isEmpty ? "" : core.current_file_name().toString()
        let locked = !decodeErr.isEmpty && phKind == 3
        if decodeErr != decodeError || name != decodeErrorName || locked != pdfLocked {
            let info = !decodeErr.isEmpty && core.current_nothing_to_show()
            // At once, as the archive's card.
            decodeError = decodeErr
            decodeErrorName = name
            decodeIsInfo = info
            decodeTitle = core.current_failure_title().toString()
            pdfLocked = locked
            photoLibraryHere = info && core.photo_library_presented()
        }
        // Keep the toolbar's Play-Animation button in step with motion state the discrete
        // input paths miss: a new item reached under hold-to-blaze, or playback finishing on
        // its own. Cheap reads (the current item's motion is cached); full re-sync only on a
        // change. (Both accessors are cache hits here — the tick above primed them.)
        let hasMotion = core.current_has_motion()
        let playing = core.motion_playing()
        if hasMotion != lastHasMotion || playing != lastPlaying {
            lastHasMotion = hasMotion
            lastPlaying = playing
            syncToolbar()
        }
        updatePacing()
    }

    /// Continuous while the engine has work or an imminent wake; a precise timer for a
    /// far-out wake; fully idle (link paused, no timers) otherwise. Mirrors the winit
    /// shell's ControlFlow::WaitUntil/Wait decision.
    private func updatePacing() {
        guard let pump = framePump else { return }
        wakeTimer?.invalidate()
        wakeTimer = nil
        if core.work_pending() {
            pump.paused = false
            return
        }
        guard let delay = requestedWakeDelay else {
            pump.paused = true // idle: the next input/panel/wake kicks us awake
            return
        }
        if delay <= 0.02 {
            pump.paused = false // within ~a frame — stay on the link
        } else {
            pump.paused = true
            let timer = Timer(timeInterval: delay, repeats: false) { [weak self] _ in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.framePump?.paused = false
                    self.pump()
                }
            }
            RunLoop.main.add(timer, forMode: .common)
            wakeTimer = timer
        }
    }

    /// Any input may start work (a hold, a decode, an open) — make sure the loop is alive;
    /// it re-pauses itself once the engine goes quiet.
    func kick() {
        framePump?.paused = false
    }

    /// The model `wakeFramePump` is for. There's one per app.
    fileprivate static weak var awake: CoreModel?
    fileprivate func wake() { kick() }

    // PB_TRACE pump-load diagnostics: the main-thread pump's tick rate + cost. Before the
    // native-video `work_pending` fix (2026-07-15) this spun at the display refresh (120 Hz)
    // during OS-presented playback; this confirms it now idles, and flags any pump-duration
    // spike that could hitch presentation. Windowed ~2 s.
    @ObservationIgnored private var pumpWinStart = DispatchTime.now()
    @ObservationIgnored private var pumpWinTicks = 0
    @ObservationIgnored private var pumpWinNanos: UInt64 = 0
    @ObservationIgnored private var pumpWinMaxNanos: UInt64 = 0

    /// Fold one `pump()` wall-time into the current window; emit + reset ~every 2 s. Called
    /// from `FramePump.fire` only when `blazeTraceEnabled`.
    func recordPumpTick(_ nanos: UInt64) {
        pumpWinTicks += 1
        pumpWinNanos &+= nanos
        if nanos > pumpWinMaxNanos { pumpWinMaxNanos = nanos }
        let elapsed =
            Double(DispatchTime.now().uptimeNanoseconds &- pumpWinStart.uptimeNanoseconds) / 1e9
        guard elapsed >= 2.0 else { return }
        let busyPct = Double(pumpWinNanos) / 1e9 / elapsed * 100
        blazeTrace(
            String(
                format: "pump diag: %.1fs — %d ticks (%.0f/s), %.1f%% main busy, avg %.2fms max %.2fms",
                elapsed, pumpWinTicks, Double(pumpWinTicks) / elapsed, busyPct,
                Double(pumpWinNanos) / Double(pumpWinTicks) / 1e6, Double(pumpWinMaxNanos) / 1e6))
        pumpWinStart = DispatchTime.now()
        pumpWinTicks = 0
        pumpWinNanos = 0
        pumpWinMaxNanos = 0
    }

    // MARK: - The wgpu canvas (NS1 item 2)

    /// Stand the Rust renderer up on the view's `CAMetalLayer`. The layer is retained by
    /// the view; `detachCanvas` drops the renderer before the view dies (the FFI layer
    /// contract), so passing the unretained pointer bits is sound.
    func attachCanvas(layer: CAMetalLayer, pixelSize: CGSize, scale: CGFloat) {
        let ptr = UInt(bitPattern: Unmanaged.passUnretained(layer).toOpaque())
        core.attach_layer(ptr, UInt32(pixelSize.width), UInt32(pixelSize.height), Float(scale))
        configureEDR(on: layer)
        core.render()
        log("canvas attached (\(Int(pixelSize.width))×\(Int(pixelSize.height)) @\(scale)x)")
        drainEffects()
        applyStartupWindowState()
        // The window exists now — stand the toolbar up on it (idempotent; a scene rebuild
        // that re-attaches the canvas won't create a second controller).
        installToolbarIfNeeded()
    }

    // MARK: - Startup window state + geometry persistence (finalize item 2)

    /// Honor the Startup setting (Fullscreen / Windowed / Remember) and the remembered
    /// windowed geometry — the settings the egui build honors that were dead here.
    ///
    /// settings.toml is the ONLY frame restorer: SwiftUI's own frame persistence is
    /// disabled below, because the two restorers fought — SwiftUI re-applied its
    /// remembered size (off from ours by exactly the title-bar height, 32 pt) ~10 ms
    /// after our restore, and the old 0.6 s re-assert then snapped it back in plain
    /// sight (the owner-reported "opens, then shortens" glitch; trace 2026-07-03).
    /// A short-lived resize guard now corrects any remaining clobber the moment it
    /// lands — before the window is meaningfully visible — then retires.
    private func applyStartupWindowState() {
        guard let window = hostWindow else {
            startupSettled = true
            return
        }
        window.isRestorable = false // settings.toml is the restorer here, not Cocoa
        // Kill SwiftUI's frame persistence: stop future saves AND delete the already-
        // stored value, so no stale remembered size re-applies on this or any later
        // launch. (Empty name = SwiftUI used scene storage instead; the guard below
        // still catches that clobber.)
        let autosave = window.frameAutosaveName
        if !autosave.isEmpty {
            _ = window.setFrameAutosaveName("")
            NSWindow.removeFrame(usingName: autosave)
        }
        let saved = savedWindowFrame()
        log(
            "startup restore: saved=\(saved.map { "\($0)" } ?? "nil") "
                + "fullscreen=\(core.startup_fullscreen()) window=\(window.frame)")
        if core.startup_fullscreen() {
            // Land F mode on the monitor the user was on: place the window at the
            // remembered windowed frame FIRST, so setWindowMode fullscreens that
            // screen — and captures the right frame to restore on an F exit — instead
            // of whatever screen SwiftUI created the window on (task #42).
            if let frame = saved {
                window.setFrame(frame, display: false)
            }
            // Not from here. This runs inside the canvas's `viewDidMoveToWindow`, which SwiftUI calls while AppKit
            // lays the new window out, and the switch takes the title bar off, resizes the window, lays it out again
            // and orders it front. Blaze crashed on every start into full screen (0.10.0 to 0.11.0, macOS 27.2), and
            // "Remember" kept it that way. A block on the main queue can't run inside that layout. The window stays
            // unseen until then, so no small window flashes up first.
            let alpha = window.alphaValue
            window.alphaValue = 0
            startupFullscreenPending = true
            DispatchQueue.main.async { [weak self, weak window] in
                guard let window else { return }
                window.alphaValue = alpha
                // Not if F was pressed meanwhile, or the canvas has moved to another window.
                guard let self, self.startupFullscreenPending, window === self.hostWindow else {
                    self?.startupSettled = true
                    return
                }
                self.setWindowMode(fullscreen: true)
                self.beginLaunchFrameGuard(target: window.frame, window: window, expectFullscreen: true)
            }
            return
        }
        guard let frame = saved else {
            startupSettled = true
            return
        }
        window.setFrame(frame, display: true)
        beginLaunchFrameGuard(target: frame, window: window)
    }

    /// For the first ~2 s after the restore, snap any programmatic resize OR move away
    /// from the restored frame straight back (SwiftUI's launch layout re-applying its
    /// remembered size — and, with its frame autosave severed, re-CENTERING the window
    /// on the main screen, which is a pure didMove the old resize-only guard never saw:
    /// the #42 "always restarts in the middle of the primary monitor" mechanism). User
    /// interaction or a mode change ends the guard — the user's intent wins — and a
    /// correction cap keeps any unforeseen frame war finite. A launch into the F speed
    /// mode guards its fullscreen frame the same way (`expectFullscreen`).
    private func beginLaunchFrameGuard(
        target: NSRect, window: NSWindow, expectFullscreen: Bool = false
    ) {
        launchFrameCorrections = 0
        launchFrameExpectsFullscreen = expectFullscreen
        launchFrameGuards = [
            NSWindow.didResizeNotification, NSWindow.didMoveNotification,
        ].map { name in
            NotificationCenter.default.addObserver(
                forName: name, object: window, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.enforceLaunchFrame(target) }
            }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 2.0) { [weak self] in
            self?.endLaunchFrameGuard()
        }
    }

    private func enforceLaunchFrame(_ target: NSRect) {
        guard let window = hostWindow else {
            endLaunchFrameGuard()
            return
        }
        // The user (a mode toggle, a native-fullscreen transition, a drag) owns the
        // frame now — stand down.
        if speedModeFullscreen != launchFrameExpectsFullscreen
            || window.styleMask.contains(.fullScreen)
            || window.inLiveResize || NSEvent.pressedMouseButtons != 0
        {
            endLaunchFrameGuard()
            return
        }
        guard window.frame != target else { return }
        launchFrameCorrections += 1
        guard launchFrameCorrections <= 4 else {
            log("launch frame guard: giving up after \(launchFrameCorrections) corrections")
            endLaunchFrameGuard()
            return
        }
        log("launch frame guard: \(window.frame) → snapping back to \(target)")
        window.setFrame(target, display: true)
    }

    private func endLaunchFrameGuard() {
        for g in launchFrameGuards {
            NotificationCenter.default.removeObserver(g)
        }
        launchFrameGuards.removeAll()
        startupSettled = true // the frame is user-intent from here — geometry notes may record
    }

    @ObservationIgnored private var launchFrameGuards: [NSObjectProtocol] = []
    /// Launch settling is over — `noteWindowGeometry` may record. Until then the
    /// move/resize observers see SwiftUI's own launch placement (its scene-storage frame
    /// lands BEFORE our restore in some launches — a race, trace 2026-07-03), and
    /// recording it would clobber the loaded `settings.window` in memory — making the
    /// restore a no-op — and then the debounced save would overwrite the REAL remembered
    /// geometry on disk. That self-clobber was #42's "position sticks but size doesn't."
    @ObservationIgnored private var startupSettled = false
    /// A start into full screen that hasn't switched yet (see `applyStartupWindowState`).
    @ObservationIgnored private var startupFullscreenPending = false
    @ObservationIgnored private var launchFrameCorrections = 0
    @ObservationIgnored private var launchFrameExpectsFullscreen = false

    /// The saved geometry as an AppKit frame, or nil when absent / not meaningfully on
    /// any connected screen. Stored values use winit's convention (physical px,
    /// top-left virtual-desktop origin, scaled by the monitor the window was on —
    /// shared with the egui build); AppKit wants points with a bottom-left origin
    /// relative to the primary screen.
    ///
    /// The source monitor's scale isn't recorded, so each connected screen's scale is
    /// hypothesized in turn and a candidate accepted when it lands meaningfully on the
    /// screen whose scale produced it. Dividing by the *launch* window's backing scale
    /// (the old behavior) restored a frame saved on a different-DPI monitor to the
    /// wrong place entirely on a mixed-DPI setup (1x ultrawide + 2x Studio — the #42
    /// "restarts on the wrong monitor" mechanism: the mis-scaled frame failed the
    /// visibility check and silently fell back to SwiftUI's default screen).
    private func savedWindowFrame() -> NSRect? {
        let g = core.saved_geometry()
        guard g.present else { return nil }
        let primaryTop = NSScreen.screens.first?.frame.maxY ?? 0
        for screen in NSScreen.screens {
            let scale = screen.backingScaleFactor
            let size = NSSize(width: CGFloat(g.w) / scale, height: CGFloat(g.h) / scale)
            let origin = NSPoint(
                x: CGFloat(g.x) / scale,
                y: primaryTop - CGFloat(g.y) / scale - size.height
            )
            let frame = NSRect(origin: origin, size: size)
            // Meaningfully visible on the hypothesized screen (the geometry_on_screen
            // intent, evaluated in AppKit space).
            let overlap = screen.visibleFrame.intersection(frame)
            if overlap.width >= 100 && overlap.height >= 40 {
                return frame
            }
        }
        return nil
    }

    /// Window moved/resized: refresh the remembered geometry (winit's
    /// `track_windowed_geometry` — the core dedupes and owns the debounced save).
    /// Suppressed until the startup restore settles — see `startupSettled`.
    private func noteWindowGeometry() {
        // The Mac's own full screen isn't a size anybody chose, nor is the way in and out (task #340).
        guard startupSettled, !speedModeFullscreen, !inNativeFullScreen, let window = hostWindow else { return }
        let scale = window.backingScaleFactor
        let primaryTop = NSScreen.screens.first?.frame.maxY ?? 0
        let f = window.frame
        core.note_window_geometry(
            Int32((f.minX * scale).rounded()),
            Int32(((primaryTop - f.maxY) * scale).rounded()),
            UInt32((f.width * scale).rounded()),
            UInt32((f.height * scale).rounded())
        )
        kick() // the core tick flushes the debounced save once the user stops
    }

    /// Off until everything for them is there (task #179).
    var playsAudioFiles: Bool { !core.audio_extensions().toString().isEmpty }

    func canvasResized(pixelSize: CGSize, scale: CGFloat) {
        blazeTrace("canvasResized px=\(Int(pixelSize.width))x\(Int(pixelSize.height)) scale=\(scale)")
        core.resized(UInt32(pixelSize.width), UInt32(pixelSize.height), Float(scale))
        if let layer = canvasLayer {
            // A surface reconfigure can reset the layer's colorspace — re-assert, exactly
            // like the winit shell does after its resize handling.
            configureEDR(on: layer)
        }
        core.render()
        drainEffects()
        // The render above can be DROPPED by the surface (Lost/Outdated/Timeout —
        // routine mid resize/fullscreen churn); the core flags it (`redraw_pending` →
        // `work_pending`) and the tick loop retries. Wake the pump so that retry runs
        // even from idle — it re-pauses itself once the engine goes quiet.
        kick()
    }

    func detachCanvas() {
        canvasLayer = nil
        canvasEDR = CanvasEDR()
        core.detach_layer()
    }

    @ObservationIgnored private var canvasEDR = CanvasEDR()

    /// Attach and resize can reset the surface. On display notifications,
    /// compare the final state of the window's own screen once per frame.
    private func configureEDR(on layer: CAMetalLayer, surfaceReset: Bool = true) {
        canvasLayer = layer
        guard core.wants_edr() else {
            canvasEDR = CanvasEDR()
            return
        }
        let screen = hostWindow?.screen ?? NSScreen.main
        // Current headroom can be ~1 until after HDR pixels reach the panel.
        let potential = screen?.maximumPotentialExtendedDynamicRangeColorComponentValue ?? 1
        if let headroom = canvasEDR.configure(layer, potential: potential, surfaceReset: surfaceReset) {
            core.set_edr_headroom(headroom)
        }
    }

    /// Never acquire a Metal drawable inside AppKit's screen callbacks. A
    /// burst across multiple displays blocked nextDrawable for seconds on
    /// the main thread, starving both presentation and the audio queue.
    private func scheduleEDRRefresh() {
        if canvasEDR.invalidate() { kick() }
    }

    /// The attached canvas layer, kept weakly-by-convention (the view owns it; cleared in
    /// `detachCanvas`) so resize can re-assert the EDR colorspace.
    @ObservationIgnored private weak var canvasLayer: CAMetalLayer?
    /// The canvas view, so a window-mode transition can re-report its settled pixel size
    /// (`reportSizeNow`) when AppKit doesn't re-fire the view's `layout()` on its own.
    @ObservationIgnored weak var canvasView: MetalCanvasNSView?

    /// The active native video player (task 79.9): `AVPlayer` + `AVPlayerLayer` over the
    /// canvas, commanded by the core's `PlayVideo`/`StopVideo` effects. macOS-only; the
    /// single media authority (the Rust core keeps only a passive proxy).
    @ObservationIgnored private var nativeVideo: NativeVideoPlayer?
    /// A photo library's video that Photos hasn't handed over yet (task #88).
    @ObservationIgnored private var libraryFilm: LibraryFilm?
    /// The next slide's.
    @ObservationIgnored private var filmAhead: FilmAhead?

    /// The active sample-buffer video presenter (video-overhaul Phase 3): FFmpeg
    /// (Rust) demux → `AVSampleBufferDisplayLayer`, for containers `AVPlayer` can't
    /// demux (MKV/WebM) — commanded by the core's `PlaySampleBuffer`/`StopVideo`/…
    /// effects. Mutually exclusive with `nativeVideo` (one Apple presenter at a
    /// time); it reports state through the same `nativeVideo*` callbacks, so the
    /// core drives both through one `Native` proxy.
    @ObservationIgnored private var sampleBufferVideo: SampleBufferPresenter?

    /// The session-video audio sink (task #84 §7): AVAudioEngine over the Rust FFmpeg
    /// audio decoder, for session-backed (FFmpeg) videos — commanded by the core's
    /// `StartVideoAudio`/`StopVideoAudio`/… effects; its clock samples flow back ~4×/s
    /// from `pump()`.
    @ObservationIgnored private var sessionAudio: SessionAudioPlayer?

    // MARK: - Effects out

    /// Pull the effect queue dry and execute each effect — always on the main actor.
    private func drainEffects() {
        while let effect = core.next_effect() {
            apply(effect)
        }
        // SwiftUI may have clobbered the F-mode chrome during any UI pass since the last
        // drain — re-assert it (compare-before-set, so a no-op in the steady state).
        assertWindowChrome()
    }

    private func apply(_ effect: CoreEffectFfi) {
        switch effect {
        case .RequestRender:
            core.render()
            log("RequestRender")
        case .SetTitle(let title):
            let t = title.toString()
            // Split `name (idx/n)` into a filename title + an "N of M" subtitle for the
            // unified toolbar (the empty-state "Blaze Viewer" just sets the title).
            applyWindowTitle(t)
            contextGuide = Documentation.Guide(rawValue: core.context_guide())
            pdfText.update(core)
            // SetTitle fires exactly when the displayed item changes — the right cadence
            // for the title-bar proxy icon too (hover the title bar to reveal/drag it;
            // hover-to-reveal is standard since macOS 11).
            refreshProxyIcon()
            log("SetTitle(\"\(t)\")")
        case .SetWake(let seconds):
            requestedWakeDelay = seconds
        case .ClearWake:
            requestedWakeDelay = nil
        case .Quit:
            log("Quit → NSApp.terminate")
            terminateNow()
        case .ShellFlowAction(let id):
            // A host-side flow command by stable Action id. Esc arrives HERE (the keymap
            // resolves Escape → Action::Quit → a host-side flow action), not as .Quit.
            let action = id.toString()
            log("ShellFlowAction(\"\(action)\")")
            if action == "quit" {
                terminateNow()
            } else if action == "documentation", !NSWorkspace.shared.open(Documentation.index) {
                presentMessageAlert("Couldn’t open the browser.")
            }
        case .ReportError(let msg):
            // A user-facing error (bad open, refused archive, …) — a native alert.
            let text = msg.toString()
            log("ERROR: \(text)")
            presentMessageAlert(text)
        case .CloseDialog:
            // Programmatic close (the answer was processed / the op finished). Setting
            // activeSheet directly never routes through userDismissedSheet().
            log("CloseDialog (sheet was \(activeSheet?.rawValue ?? "none"))")
            activeSheet = nil
            dialogChecking = false
            passwordEntry = ""
        case .SetDialogChecking:
            dialogChecking = true
        case .OpenFilePanel(let dir):
            presentOpenPanel(startDir: dir.toString(), choosingFolders: false)
        case .OpenFolderPanel(let dir):
            presentOpenPanel(startDir: dir.toString(), choosingFolders: true)
        case .ShowSavePanel(let requestId, let dir, let name, let ext):
            presentSavePanel(
                requestId: requestId, startDir: dir.toString(), suggestedName: name.toString(),
                fileExtension: ext.toString())
        case .SetCursor(let kind):
            applyCursor(kind.toString())
        case .WriteClipboard:
            writeClipboard()
        case .PasteFiles(let moving):
            browse.paste(FileClipboard.read(from: .general), moving: moving, ours: FileClipboard.isOurs(.general))
        case .ShowInPhotos(let photo):
            let id = photo.toString()
            Task { [weak self] in
                guard let problem = await ApplePhotos.show(id), let self else { return }
                self.core.toast(problem)
                self.kick()
            }
        case .RevealPath(let path):
            NSWorkspace.shared.activateFileViewerSelecting([
                // Said to be no folder, or this would ask its drive.
                URL(fileURLWithPath: path.toString(), isDirectory: false)
            ])
            log("RevealPath")
        case .AskOpenElsewhere(let path): askToOpenElsewhere(path.toString())
        case .OpenElsewhere(let path): openElsewhere(path.toString())
        case .StartLiveAudio(let path, let atSecs):
            startLiveAudio(path: path.toString(), atSecs: atSecs)
        case .StopLiveAudio:
            stopLiveAudio()
        case .Speak(let text):
            speakDescription(text.toString())
        case .StopSpeech:
            speechSynthesizer.stopSpeaking(at: .immediate)
        case .PauseLiveAudio:
            liveAudio?.pause()
        case .ResumeLiveAudio:
            liveAudio?.play()
        // Session-video audio (task #84 §7, plan §7/1E): the FFmpeg-backed sink for
        // session videos, now decoded OFF the main actor (R5). Open is async:
        // until it lands the clock reports Opening; a no-audio / open / graph
        // failure reports Failed and the session degrades to silent — so init is
        // non-failable and there is no nil check here.
        case .StartVideoAudio(let sessionId, let muted):
            sessionAudio?.stop()
            sessionAudio = SessionAudioPlayer(sessionId: sessionId, muted: muted, gain: movieGain)
        case .StartAudio(let sessionId, let muted, let start):
            sessionAudio?.stop()
            let song = SessionAudioPlayer(
                sessionId: sessionId, muted: muted, gain: movieGain, isSong: true)
            if start > 0 { song.seek(toSeconds: start) }
            sessionAudio = song
        case .StopVideoAudio:
            sessionAudio?.stop()
            sessionAudio = nil
        case .PauseVideoAudio:
            sessionAudio?.pause()
        case .ResumeVideoAudio:
            sessionAudio?.resume()
        case .SeekVideoAudio(let seconds):
            sessionAudio?.seek(toSeconds: seconds)
        case .SetVideoAudioMuted(let muted):
            sessionAudio?.setMuted(muted)
        case .SetPlaybackSpeed(let speed):
            sessionAudio?.setSpeed(speed)
            nativeVideo?.setSpeed(speed)
        case .PlayVideo(let path, let sessionId, let muted, let startSecs):
            playNativeVideo(
                path: path.toString(), sessionId: sessionId, muted: muted, startSecs: startSecs)
        case .PlayVideoBytes(let name, let sessionId, let muted, let startSecs):
            playNativeVideoBytes(
                name: name.toString(), sessionId: sessionId, muted: muted, startSecs: startSecs)
        case .PlayLibraryVideo(
            let id, let motion, let mayDownload, let sessionId, _, let startSecs):
            playLibraryVideo(
                id: id.toString(), motion: motion, mayDownload: mayDownload, sessionId: sessionId,
                startSecs: startSecs)
        case .SlideProgress(let part, let left):
            toolbarController?.slideProgress(part: Double(part), left: Double(left))
        case .PrepareLibraryVideo(let id, let motion, let mayDownload):
            prepareLibraryVideo(id: id.toString(), motion: motion, mayDownload: mayDownload)
        case .PlaySampleBuffer(let sessionId, let muted, let startSecs):
            playSampleBufferVideo(sessionId: sessionId, muted: muted, startSecs: startSecs)
        case .RequestVideoPoster(let requestId, let item, let name, let maxEdge):
            generateArchivePoster(
                requestId: requestId, item: item, name: name.toString(), maxEdge: maxEdge)
        case .GrabVideoFrame(let requestId, let sessionId, let atSecs, let maxEdge):
            grabVideoFrame(
                requestId: requestId, sessionId: sessionId, atSecs: atSecs, maxEdge: maxEdge)
        case .StopVideo(let sessionId):
            // Session-gated: a StopVideo for a superseded session must not tear down
            // the current one (a newer Play may already have replaced it). Routed to
            // whichever Apple presenter is active (mutually exclusive).
            if libraryFilm?.sessionId == sessionId {
                libraryFilm?.cancel()
                libraryFilm = nil
            }
            if nativeVideo?.sessionId == sessionId {
                nativeVideo?.stop()
                nativeVideo = nil
            }
            if sampleBufferVideo?.sessionId == sessionId {
                sampleBufferVideo?.stop()
                sampleBufferVideo = nil
            }
        case .PauseVideo(let sessionId):
            if nativeVideo?.sessionId == sessionId { nativeVideo?.pause() }
            if sampleBufferVideo?.sessionId == sessionId { sampleBufferVideo?.pause() }
        case .ResumeVideo(let sessionId):
            if nativeVideo?.sessionId == sessionId { nativeVideo?.resume() }
            if sampleBufferVideo?.sessionId == sessionId { sampleBufferVideo?.resume() }
        case .SelectAudioTrack(let row):
            // `A` / `Shift+A`. The rows are the core's, but the switch is ours — and the
            // core stepped from a row index, so refresh the snapshot before acting or the
            // locator lookup would read a list that no longer matches.
            core.audio_picker_refresh()
            selectAudioTrack(Int(row))
        case .SeekVideoBy(let sessionId, let generation, let deltaMs):
            // Arrow-key seek (±2s / Shift ±10s). The player resolves + clamps the delta and
            // reports back so the proxy's in-flight/generation bookkeeping stays honest.
            if nativeVideo?.sessionId == sessionId {
                nativeVideo?.seek(byMilliseconds: deltaMs, generation: generation)
            }
            if sampleBufferVideo?.sessionId == sessionId {
                sampleBufferVideo?.seek(byMilliseconds: deltaMs, generation: generation)
            }
        case .SeekVideoTo(let sessionId, let generation, let position):
            pendingSeekTarget = nil
            if nativeVideo?.sessionId == sessionId {
                nativeVideo?.seekChapter(seconds: position, generation: generation)
            } else if sampleBufferVideo?.sessionId == sessionId {
                sampleBufferVideo?.seekChapter(seconds: position, generation: generation)
            }
            refreshChapters()
        case .StepVideo(let sessionId, let forward):
            if nativeVideo?.sessionId == sessionId { nativeVideo?.step(forward: forward) }
            if sampleBufferVideo?.sessionId == sessionId { sampleBufferVideo?.step(forward: forward) }
        case .SetVideoMuted(let sessionId, let muted):
            if nativeVideo?.sessionId == sessionId { nativeVideo?.setMuted(muted) }
            if sampleBufferVideo?.sessionId == sessionId { sampleBufferVideo?.setMuted(muted) }
        case .SetWindowMode(let fullscreen):
            log("SetWindowMode(fullscreen: \(fullscreen))")
            setWindowMode(fullscreen: fullscreen)
            // Entering the borderless speed mode by mouse hides all chrome (the toolbar and
            // menu bar auto-hide) — a mouse user has no visible way back out, so hint the key.
            // Only when the toggle came by mouse (a keyboard user just pressed it themselves).
            if fullscreen {
                if fullscreenHintFromMouse { showFullscreenHint() }
            } else {
                hideFullscreenHint() // exiting — a "press F to exit" notice is now stale
            }
            fullscreenHintFromMouse = false
        case .HideWindow:
            hostWindow?.orderOut(nil)
        case .TrashSound(let undone):
            (undone ? TrashSound.undo : .trash).play()
        case .MenuStateChanged:
            syncSelection()
            menuBar?.sync(core.menu_state())
            reassertMenuBar() // belt-and-braces beside the KVO watch
            syncToolbar()
        case .PanelsChanged:
            if sampleBufferVideo != nil || sessionVideoActive { refreshChapters() }
            if idleCursorHidden && !pointerOverPicture { restoreIdleCursor() }
            // A natively-presented panel changed — re-pull the Help model + visibility,
            // the empty-state Open panel's visibility, and the Inspector (visibility +
            // tab + rows; async OCR / describe results re-signal here too).
            contextGuide = Documentation.Guide(rawValue: core.context_guide())
            refreshHelp()
            openPanelVisible = core.open_panel_visible()
            emptyAlbum = core.empty_album().toString()
            treeIsLibrary = core.tree_is_library()
            menuBar?.syncPlace(
                library: treeIsLibrary, order: core.album_order(),
                burstIn: core.burst_parent().toString())
            canChangeLibrary = core.library_can_change()
            canRemoveFromAlbum = core.can_remove_from_album()
            syncAlbumCommands()
            if watchesAlbumKeys { albumKeyNews &+= 1 }
            refreshInspector()
            refreshExportPanel()
            refreshTree()
            refreshThumbs()
            browse.refresh()
            rename.refresh()
            if !rename.state.shown, let panel = renamePanel {
                renamePanel = nil
                panel.close()
            }
            syncToolbar() // the folder-tree / inspector toggle state lives here, not MenuState
        case .ShowContextMenu(
            let hasImage, let hasMotion, let canReveal, let canModifyFile, let fullscreen,
            let comparePinned, let comparePinnedHere, let canExport
        ):
            popContextMenu(
                hasImage: hasImage, hasMotion: hasMotion,
                canReveal: canReveal, canModifyFile: canModifyFile, fullscreen: fullscreen,
                comparePinned: comparePinned, comparePinnedHere: comparePinnedHere,
                canExport: canExport
            )
        case .ShowDialog(let kind):
            showDialog(kind.toString())
        case .LeaveNativeFullscreen:
            // On the way in or out there's nothing to do: it's leaving, or can't turn round.
            if let window = hostWindow, window.styleMask.contains(.fullScreen), !nativeFullScreen.isMoving() {
                window.toggleFullScreen(nil)
            }
        case .Other:
            log("Other (not yet bridged)")
        }
    }

    /// Dev diagnostics. The NS1 on-screen effect log retired with the NS2 dialogs; a
    /// terminal launch (`swift run`, the dev build-run loop) still sees the trace.
    /// Quit with a zombie watchdog. `NSApp.terminate` is a *request*: SwiftUI's
    /// termination machinery (or a modal session in flight) can silently defer or
    /// absorb it — and because the quit path hides the window first (`HideWindow`
    /// drains before the terminate), a swallowed terminate leaves an invisible live
    /// process. LaunchServices then "reopens" that zombie on every `open`, which is
    /// how a freshly built app can appear stale. The Esc teardown writes nothing to
    /// disk by design (privacy #2 — there is no flush step to lose), so if we're
    /// still alive shortly after asking nicely, exiting hard forfeits nothing.
    private func terminateNow() {
        NSApp.terminate(nil)
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) {
            NSLog("\(appName): NSApp.terminate was deferred — hard exit (zombie watchdog)")
            exit(0)
        }
    }

    private func log(_ text: String) {
        #if DEBUG
            // Uptime-stamped (ms precision) so event ordering around a bug is readable.
            print("PB[\(String(format: "%10.3f", ProcessInfo.processInfo.systemUptime))]: \(text)")
        #endif
    }

    // MARK: - Native handlers (the genuinely-platform effects)

    /// Whether an NSOpenPanel is up — the key monitor passes events through untouched then,
    /// so typing in the panel (its search field, ⌘-shortcuts) isn't swallowed by the viewer.
    /// Tracked (not `@ObservationIgnored`) so the welcome screen's Open buttons can disable
    /// themselves while it's up — the empty-state view is the one place a view reads this.
    private(set) var panelOpen = false

    /// The native open panel (`CoreEffect::OpenFilePanel`/`OpenFolderPanel`). Mirrors the
    /// winit shell's rfd usage: files default to the images+archives filter (a picked `.zip`
    /// opens as an archive), multi-select allowed; results feed `open_paths` — the same
    /// classify-and-open path as a Finder drop. Guarded against re-entry: `open_file`/
    /// `open_folder` have no menu/keyboard gating of their own, so without this, invoking
    /// either again (⌘O, the menu, or — before they disabled — the welcome buttons) while
    /// a panel is already up spawned a second `NSOpenPanel` stacked on the first.
    private func presentOpenPanel(startDir: String, choosingFolders: Bool) {
        restoreIdleCursor()
        guard !panelOpen else {
            log("presentOpenPanel: already up — ignoring duplicate request")
            return
        }
        let panel = NSOpenPanel()
        panel.canChooseFiles = !choosingFolders
        panel.canChooseDirectories = choosingFolders
        panel.allowsMultipleSelection = !choosingFolders
        panel.directoryURL = URL(fileURLWithPath: startDir, isDirectory: true)
        if !choosingFolders {
            // Images + video + 3D models + archives — mirror IMAGE_FILTER_EXTS + VIDEO_FILTER_EXTS
            // (+zip/7z) in blaze-app/src/main.rs. A container AVFoundation can't play still
            // shows here but fails gracefully on open (nativeVideoFailed → Message dialog),
            // same as an unreadable archive. (No "All files" escape hatch — NSOpenPanel has
            // no filter popup like Windows'; anything exotic comes in via a folder or a drop.)
            let exts = [
                "jpg", "jpeg", "jpe", "jfif", "png", "gif", "bmp", "tif", "tiff", "webp",
                "tga", "qoi", "jxl", "svg", "svgz", "heic", "heif", "avif", "hdr", "exr",
                "arw", "nef", "cr2", "cr3", "dng", "raf", "rw2", "orf", "srw", "pef", "raw",
                "mp4", "m4v", "mov", "qt", "mkv", "webm", "avi", "wmv", "asf", "mpg", "mpeg",
                "mts", "m2ts", "bdmv", "ifo", "3gp", "3g2", "f4v", "flv", "rm", "rmvb",
                // 3D models, rendered to a still (#151). `3mf` and `step` resolve to whichever
                // app's UTI owns them on this Mac (Bambu Studio's, or our imported one).
                // OpenSCAD designs (#171) are built by the user's OpenSCAD; it declares no
                // UTI, so `scad` resolves to a dynamic one, which filters just the same.
                "stl", "obj", "3mf", "step", "stp", "scad",
                // 2D CAD drawings (#169). `dxf` resolves to LibreOffice's UTI where it's
                // installed, else to our imported one; `dwg` to our imported one.
                "dxf", "dwg", "pdf",
                // Brother P-touch labels.
                "lbx",
                // The old Macs' pictures (#457).
                "pict", "pct",
                // Archives (#30 zip/7z, #102 tar family). The panel matches on the
                // FINAL extension, so `.tar.gz` needs the bare `gz` entry; a picked
                // bare `photo.jpg.gz` is refused cleanly by the classifier. UTTypes
                // that don't resolve on this OS just drop out of the filter.
                "zip", "7z",
                "tar", "tgz", "tbz2", "tbz", "tzst", "txz", "gz", "bz2", "zst", "xz",
                "rar", "cbr", "cbz",
                // Disc images, and a karaoke song as a drive reads it (#420, #421). An old Mac's archive
                // inside MacBinary is a `bin` as well (#423).
                "iso", "bin",
                // The old Macs' archives (#423): StuffIt, and BinHex around one.
                "sit", "sea", "hqx",
            ]
            let audio = core.audio_extensions().toString().split(separator: " ").map(String.init)
            // Texts, books and scene art. The general type is for a README and others that the system knows as text without an ending.
            let texts = core.text_extensions().toString().split(separator: " ").map(String.init)
            panel.allowedContentTypes = (exts + audio + texts).compactMap { UTType(filenameExtension: $0) } + (texts.isEmpty ? [] : [.text])
        }
        panelOpen = true
        panel.begin { [weak self] response in
            MainActor.assumeIsolated {
                Self.forgetPanelFolderMemory()
                guard let self else { return }
                self.panelOpen = false
                guard response == .OK, !panel.urls.isEmpty else { return }
                self.openPaths(panel.urls.map(\.path))
            }
        }
    }

    /// The native save panel for an image export (task #89, `CoreEffect::ShowSavePanel`):
    /// a sheet on the viewer window — Preview's Export idiom — allowing only the format chosen
    /// in the Export panel, starting in the folder the core chose (export-plan.md § 3.6). The answer goes
    /// back with the same request id; "" means cancelled. Afterwards AppKit's own folder
    /// memory is removed from our defaults: the app always passes `directoryURL`, so nothing
    /// is lost. The same cleanup runs after Open, including on cancel.
    private func presentSavePanel(
        requestId: UInt64, startDir: String, suggestedName: String, fileExtension: String
    ) {
        guard !panelOpen else {
            // A panel is already up: answer "cancelled" so the request doesn't linger.
            core.save_panel_resolved(requestId, "")
            return
        }
        let panel = NSSavePanel()
        // The format's own type (public.jpeg-xl, public.avif, …), so the panel enforces its
        // extension; an extension the system somehow doesn't know still gets a dynamic type.
        let type = UTType(filenameExtension: fileExtension) ?? .png
        panel.title = "Export as \(Self.exportFormatName(fileExtension))"
        panel.prompt = "Export"
        panel.nameFieldStringValue = suggestedName
        panel.directoryURL = URL(fileURLWithPath: startDir, isDirectory: true)
        panel.allowedContentTypes = [type]
        panel.canCreateDirectories = true
        panel.isExtensionHidden = false
        panelOpen = true
        let finish: (NSApplication.ModalResponse) -> Void = { [weak self] response in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.panelOpen = false
                let path = response == .OK ? (panel.url?.path ?? "") : ""
                self.core.save_panel_resolved(requestId, path)
                Self.forgetPanelFolderMemory()
                self.kick() // the export worker needs the pump polling
                self.drainEffects()
            }
        }
        if let window = hostWindow {
            panel.beginSheetModal(for: window, completionHandler: finish)
        } else {
            panel.begin(completionHandler: finish)
        }
    }

    /// The format's name for the save panel's title, from the extension the core asks for
    /// (`FormatChoice::extension` → `FormatChoice::label`).
    static func exportFormatName(_ ext: String) -> String {
        switch ext {
        case "jpg": return "JPEG"
        case "webp": return "WebP"
        case "jxl": return "JPEG XL"
        case "tif": return "TIFF"
        default: return ext.uppercased()  // PNG, AVIF, HEIC
        }
    }

    /// Remove AppKit's open/save-panel folder memory from our defaults domain (privacy #2:
    /// no involuntary trace of where the user browsed).
    static func forgetPanelFolderMemory(defaults: UserDefaults = .standard) {
        for key in ["NSOSPLastRootDirectory", "NSNavLastRootDirectory", "NSNavRecentPlaces"] {
            defaults.removeObject(forKey: key)
        }
    }

    @ObservationIgnored private var idleCursorHidden = false

    /// SwiftUI panels and the playback bar can cover the canvas without
    /// moving the pointer. Check the frontmost view when the timeout fires.
    private var pointerOverPicture: Bool {
        guard let window = hostWindow, let canvas = canvasView, window.isKeyWindow,
              menuTrackingDepth == 0, !panelOpen, !videoBarInUse, !panelResizeCursorActive,
              NSEvent.pressedMouseButtons == 0, let content = window.contentView
        else { return false }
        let point = window.mouseLocationOutsideOfEventStream
        guard !canvas.isInToolbar(point) else { return false }
        return content.hitTest(content.superview?.convert(point, from: nil) ?? point) === canvas
    }

    private func restartCursorTimer() {
        core.pointer_activity()
        kick()
    }

    private func restoreIdleCursor() {
        if idleCursorHidden {
            NSCursor.setHiddenUntilMouseMoves(false)
            idleCursorHidden = false
        }
    }

    /// `CoreEffect::SetCursor` → NSCursor. "hidden" uses hide-until-mouse-moves, matching
    /// the viewer's cursor etiquette (any movement brings it back). The canvas view also
    /// re-asserts `desiredCursor` on AppKit's `cursorUpdate` pass, so a window-edge resize
    /// cursor (or any SwiftUI cursor rect) can't leak over the canvas.
    private func applyCursor(_ kind: String) {
        // While a panel's resize strip owns the cursor, ignore the core's cursor
        // intent. The core reacts to pointer-moves over the photo *beneath* the panel
        // (it doesn't know the panel is there) and emits an arrow/grab `SetCursor` on
        // essentially every move — which would stomp the resize cursor back a pixel
        // after the strip's hover set it, so the ↔ only flashed for ~1pt. The strip's
        // hover owns the cursor until the pointer leaves it (see `setPanelResizeCursor`).
        if kind != "hidden" { restoreIdleCursor() }
        if panelResizeCursorActive { return }
        switch kind {
        case "hidden":
            guard !idleCursorHidden, pointerOverPicture else { return }
            idleCursorHidden = true
            NSCursor.setHiddenUntilMouseMoves(true)
            return
        case "grab":
            desiredCursor = .openHand
        case "grabbing":
            desiredCursor = .closedHand
        case "pointer":
            desiredCursor = .pointingHand
        default:
            desiredCursor = .arrow
        }
        // Over a text it's the text's. The core says this with every move, as it doesn't know what lies over the picture.
        if let canvasView, textVisible, canvasView.isCovered(at: canvasView.window?.mouseLocationOutsideOfEventStream ?? .zero) { return }
        desiredCursor.set()
    }

    /// A panel's resize strip claims the cursor while hovered. It must route through
    /// `desiredCursor` (not a bare `NSCursor.set()`): the canvas re-asserts `desiredCursor`
    /// on every `cursorUpdate` pass — including under the panel, since its tracking area
    /// spans the whole view — so a directly-`set()` resize cursor is stomped back to the
    /// arrow on the same event cycle and never shows. Setting the source of truth makes the
    /// re-assertion agree instead of fight. Restores the arrow on exit.
    func setPanelResizeCursor(_ active: Bool) {
        panelResizeCursorActive = active
        browse.pointerIsAtAnEdge = active
        desiredCursor = active ? .resizeLeftRight : .arrow
        desiredCursor.set()
    }

    /// True while the pointer is over a panel's resize strip — makes `applyCursor`
    /// ignore the core's competing cursor updates so the ↔ resize cursor holds across
    /// the whole strip instead of being stomped back to the arrow on the next move.
    @ObservationIgnored private var panelResizeCursorActive = false

    /// The cursor the core last asked for — the canvas re-asserts it whenever AppKit
    /// runs a cursor update over the view.
    @ObservationIgnored private(set) var desiredCursor: NSCursor = .arrow

    /// The hosting NSWindow (handed over by the canvas view) — the SetTitle target.
    @ObservationIgnored weak var hostWindow: NSWindow? {
        didSet {
            guard oldValue !== hostWindow else { return }
            // Until the new window has a toolbar, nobody may set one: it's still being built.
            if toolbarWindow !== hostWindow { toolbarInstalled = false }
            installScreenChangeClamp()
        }
    }

    @ObservationIgnored private var screenChangeObserver: NSObjectProtocol?
    @ObservationIgnored private var screenParamsObserver: NSObjectProtocol?
    #if BLAZE_MOVIE_LAB
    @ObservationIgnored private(set) var labDisplayChanges = 0
    #endif
    @ObservationIgnored private var geometryObservers: [NSObjectProtocol] = []
    @ObservationIgnored private var dragSettleTimer: Timer?

    /// Clamp-on-screen-change: dragging the window from a wide monitor to a narrower one
    /// leaves it wider than the destination screen — stock AppKit only protects titlebar
    /// reachability, never width. When the window lands on a new screen and doesn't
    /// *fit*, shrink it to the screen's visible area (never grow, and a window that fits
    /// but sits partly offscreen is left alone — parking a window half-off is a
    /// legitimate user choice). Deferred until the drag settles: the notification fires
    /// mid-drag with the button still down, and resizing a window the user is holding is
    /// the one version of this that would feel platform-hostile.
    private func installScreenChangeClamp() {
        if let old = screenChangeObserver {
            NotificationCenter.default.removeObserver(old)
            screenChangeObserver = nil
        }
        if let old = resizeTraceObserver {
            NotificationCenter.default.removeObserver(old)
            resizeTraceObserver = nil
        }
        if let old = screenParamsObserver {
            NotificationCenter.default.removeObserver(old)
            screenParamsObserver = nil
        }
        for old in geometryObservers {
            NotificationCenter.default.removeObserver(old)
        }
        geometryObservers.removeAll()
        guard let window = hostWindow else { return }
        screenChangeObserver = NotificationCenter.default.addObserver(
            forName: NSWindow.didChangeScreenNotification, object: window, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.scheduleEDRRefresh()
                self?.clampToScreenWhenSettled()
                self?.fillScreenWhenSettled()
            }
        }
        // HDR toggled / display re-configured without the window moving — the case the
        // winit build couldn't catch (it re-checks only on window move).
        screenParamsObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification,
            object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                #if BLAZE_MOVIE_LAB
                self?.labDisplayChanges += 1
                #endif
                self?.scheduleEDRRefresh()
                self?.fillScreenWhenSettled()
            }
        }
        // Remember the windowed frame across moves/resizes (#1 — the debounced save
        // lives in the core; a drag is not a write storm).
        for name in [NSWindow.didMoveNotification, NSWindow.didResizeNotification] {
            geometryObservers.append(NotificationCenter.default.addObserver(
                forName: name, object: window, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.noteWindowGeometry() }
            })
        }
        geometryObservers.append(NotificationCenter.default.addObserver(
            forName: NSWindow.willEnterFullScreenNotification, object: window, queue: .main
        ) { [weak self, weak window] _ in
            MainActor.assumeIsolated {
                guard let self, let window, !self.speedModeFullscreen else { return }
                self.nativeFullScreen.goesIn(from: window.frame)
            }
        })
        geometryObservers.append(NotificationCenter.default.addObserver(
            forName: NSWindow.willExitFullScreenNotification, object: window, queue: .main
        ) { [weak self, weak window] _ in
            MainActor.assumeIsolated { self?.nativeFullScreen.goesOut(on: window?.screen?.frame) }
        })
        for name in [NSWindow.willEnterFullScreenNotification, NSWindow.willExitFullScreenNotification] {
            geometryObservers.append(NotificationCenter.default.addObserver(
                forName: name, object: window, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.nativeFullScreen.beginsToMove() }
            })
        }
        for name in [NSWindow.didEnterFullScreenNotification, NSWindow.didExitFullScreenNotification] {
            geometryObservers.append(NotificationCenter.default.addObserver(
                forName: name, object: window, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated {
                    self?.nativeFullScreen.hasMoved()
                    self?.putBackAfterNativeFullScreen()
                    self?.nameFullScreenItem()
                    self?.noteWindowGeometry()
                }
            })
        }
        // DEBUG forensics for the owner-reported cross-monitor size weirdness: log every
        // PROGRAMMATIC resize (a hand drag has inLiveResize == true — skip those). Our
        // own clamp logs separately, so an unexplained entry here is the OS (drag-tiling
        // fill / pre-tile size restore) or SwiftUI resizing the window.
        #if DEBUG
            resizeTraceObserver = NotificationCenter.default.addObserver(
                forName: NSWindow.didResizeNotification, object: window, queue: .main
            ) { [weak self] note in
                MainActor.assumeIsolated {
                    guard let self, let w = note.object as? NSWindow, !w.inLiveResize
                    else { return }
                    self.log(
                        "window resized programmatically to "
                            + "\(Int(w.frame.width))×\(Int(w.frame.height))"
                    )
                }
            }
        #endif
    }

    @ObservationIgnored private var resizeTraceObserver: NSObjectProtocol?

    private func clampToScreenWhenSettled() {
        guard !speedModeFullscreen else { return } // F mode owns its frame
        dragSettleTimer?.invalidate()
        dragSettleTimer = nil
        // A window drag belongs to the window server — its mouse events never reach the
        // app — so poll the global button state until the user lets go.
        guard NSEvent.pressedMouseButtons != 0 else {
            clampToScreenNow()
            return
        }
        let timer = Timer(timeInterval: 0.1, repeats: true) { [weak self] timer in
            MainActor.assumeIsolated {
                guard let self, NSEvent.pressedMouseButtons == 0 else { return }
                timer.invalidate()
                self.dragSettleTimer = nil
                self.clampToScreenNow()
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        dragSettleTimer = timer
    }

    /// In Blaze's own full screen, a display has come, gone or got another size. macOS says so more than once, moves windows by itself in between, and with a monitor it can take
    /// a second or two until all of it is as it stays. So it's looked at now and a few times more, and nothing is done when the window fills its screen.
    private func fillScreenWhenSettled() {
        guard speedModeFullscreen else { return }
        for after in [0, 0.3, 1, 2.5] {
            DispatchQueue.main.asyncAfter(deadline: .now() + after) { [weak self] in self?.fillScreenNow() }
        }
    }

    private func fillScreenNow() {
        guard speedModeFullscreen, !switchingWindowMode, let window = hostWindow,
            let screen = window.screen ?? NSScreen.main, let frame = ScreenFit.filling(window.frame, screen: screen.frame)
        else { return }
        log("full screen: \(window.frame) → \(frame) after a change of the screens")
        fill(window, frame)
        canvasView?.reconcileSizeIfNeeded()
    }

    /// Grow to the screen and render the fullscreen-sized frame *inside one
    /// CoreAnimation transaction*, so the small windowed drawable is never
    /// stretched up to fill the enlarged layer for a frame — the "buttons
    /// balloon" flash. The CAMetalLayer's default `.resize` gravity would
    /// scale the stale contents to the new bounds; `display: false` suppresses
    /// AppKit's immediate stretched composite, and `reportSizeNow` reads the
    /// settled bounds to resize the surface + redraw before the commit.
    private func fill(_ window: NSWindow, _ frame: NSRect) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        window.setFrame(frame, display: false)
        // Settle the SwiftUI-driven canvas bounds *synchronously* so `reportSizeNow`
        // reads the new (fullscreen) size, not the stale windowed one — otherwise it
        // would render a small frame that the layer then stretches up to fill.
        window.contentView?.layoutSubtreeIfNeeded()
        canvasView?.reportSizeNow()
        CATransaction.commit()
    }

    private func clampToScreenNow() {
        guard let window = hostWindow, let screen = window.screen else { return }
        let visible = screen.visibleFrame
        let frame = window.frame
        let state: ScreenFit.State =
            switchingWindowMode ? .switchingMode
            : speedModeFullscreen ? .fMode : inNativeFullScreen ? .macFullScreen : .window
        guard ScreenFit.isNeeded(for: frame, in: visible, state: state) else { return }
        let fitted = Self.shrunkToFit(frame, in: visible)
        // At once. An animated one holds the app's own thread until it's over, and with it a film (task #346).
        window.setFrame(fitted, display: true)
        log("clamped oversized window to \(Int(fitted.width))×\(Int(fitted.height)) after screen change")
    }

    /// Shrink-only fit: each axis is clamped independently to `visible` (never grown),
    /// then the frame is pulled fully inside it. A frame that already fits is unchanged.
    private static func shrunkToFit(_ frame: NSRect, in visible: NSRect) -> NSRect {
        var f = frame
        f.size.width = min(f.width, visible.width)
        f.size.height = min(f.height, visible.height)
        f.origin.x = max(visible.minX, min(f.origin.x, visible.maxX - f.width))
        f.origin.y = max(visible.minY, min(f.origin.y, visible.maxY - f.height))
        return f
    }

    /// The path the proxy icon currently shows (cached so unchanged photos are a no-op).
    @ObservationIgnored private var proxyIconPath = ""
    /// The window is in the borderless fullscreen speed mode (no title bar → no proxy).
    /// Observable: ContentView drives the SwiftUI-owned titlebar surface off it
    /// (`.toolbarBackground` — the AppKit props alone get re-clobbered by SwiftUI).
    private(set) var speedModeFullscreen = false

    /// The title-bar **proxy icon** (`NSWindow.representedURL` — the winit shell's
    /// `refresh_proxy_icon` mirrored, macOS port task #12): the draggable doc icon +
    /// ⌘-click folder popup. Windowed mode only, and only for a real on-disk file that isn't
    /// on a share — an archive entry or the empty deck clears it. RAM-only, never
    /// `noteNewRecentDocumentURL:` (no Recents → privacy #2 holds).
    private func refreshProxyIcon() {
        let want = speedModeFullscreen ? "" : core.current_photo_path().toString()
        guard want != proxyIconPath else { return }
        proxyIconPath = want
        // AppKit asks the disk about the file right here, on the app's own thread (see `TitleBarFile`). On another
        // drive the icon comes when somebody stays, and after somebody else has got an answer (task #317). On a
        // share it also waits for the pointer to be over the title, where macOS shows it (task #345).
        let elsewhere = !want.isEmpty && core.current_photo_is_elsewhere()
        let onShare = !want.isEmpty && core.current_photo_is_on_a_share()
        titleBarFileOnShare = nil
        // The canvas sees the pointer over the title only where it reaches under the title bar.
        let seen = hostWindow?.styleMask.contains(.fullSizeContentView) == true
        switch TitleBarFile.of(want, elsewhere: elsewhere, onShare: onShare, pointerSeenOverTitle: seen) {
        case .none:
            hostWindow?.representedURL = nil
        case .now(let file):
            hostWindow?.representedURL = file
        case .onceItAnswers(let file):
            hostWindow?.representedURL = nil
            standFor(file, at: want, onceStayedFor: 0.2, onlyUnderThePointer: false)
        case .whenPointedAt(let file):
            hostWindow?.representedURL = nil
            titleBarFileOnShare = file
            // With the pointer resting up there, blazing still costs nothing: only a photo that's stayed on asks.
            if pointerOverTitle { standFor(file, at: want, onceStayedFor: 0.2, onlyUnderThePointer: true) }
        }
    }

    /// The window stands for `file` in its title bar once somebody has stayed on it and another thread has had an
    /// answer from its drive. A drive that doesn't answer gets no icon, and nothing waits for it.
    private func standFor(_ file: URL, at path: String, onceStayedFor stay: TimeInterval, onlyUnderThePointer: Bool) {
        DispatchQueue.main.asyncAfter(deadline: .now() + stay) { [weak self] in
            guard let self, self.proxyIconPath == path, !onlyUnderThePointer || self.pointerOverTitle else { return }
            // Whoever holds a key to go on hasn't stayed, however slowly it goes: a share is asked once they let go.
            if onlyUnderThePointer, self.core.nav_is_held() {
                self.standFor(file, at: path, onceStayedFor: 0.2, onlyUnderThePointer: true)
                return
            }
            Self.farAway.async {
                guard (try? file.checkResourceIsReachable()) == true else { return }
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.proxyIconPath == path, !onlyUnderThePointer || self.pointerOverTitle
                    else { return }
                    self.hostWindow?.representedURL = file
                    if onlyUnderThePointer { self.showTheIconUnderARestingPointer() }
                }
            }
        }
    }

    /// macOS shows the title's icon when the pointer moves over the title. An icon that arrives under a pointer at
    /// rest stays unseen until the next move, however long that takes (tried on macOS 27.3.1). So the window is told
    /// once more that the pointer is where it is.
    private func showTheIconUnderARestingPointer() {
        guard let window = hostWindow,
            let still = NSEvent.mouseEvent(
                with: .mouseMoved, location: window.mouseLocationOutsideOfEventStream, modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
                eventNumber: 0, clickCount: 0, pressure: 0)
        else { return }
        NSApp.postEvent(still, atStart: false)
    }

    /// The file on a share that the title bar would stand for, if the pointer came to the title.
    @ObservationIgnored private var titleBarFileOnShare: URL?
    /// Whether the pointer is over the window's title, as the canvas sees it (it reaches under the title bar).
    @ObservationIgnored private var pointerOverTitle = false

    /// The pointer came to the window's title or left it (task #345). On a share that's when the file's icon is
    /// worth its questions: macOS shows it only there.
    func pointerIsOverTitle(_ over: Bool) {
        guard over != pointerOverTitle else { return }
        pointerOverTitle = over
        guard over, let file = titleBarFileOnShare, hostWindow?.representedURL == nil else { return }
        standFor(file, at: proxyIconPath, onceStayedFor: 0, onlyUnderThePointer: true)
    }

    /// One at a time, so that a dead share takes no more than one thread.
    private static let farAway = DispatchQueue(label: "app.blazeviewer.far-away", qos: .utility)

    /// The Live Photo's audio player (its companion .mov's audio track). The core decides
    /// when/where; this is just the retained platform handle (the winit shell's ObjC twin).
    @ObservationIgnored private var liveAudio: AVAudioPlayer?
    /// Which sound was asked for last.
    @ObservationIgnored private var liveAudioAsk = 0
    /// Not one at a time: a share that has stopped answering mustn't keep the sound of the others.
    private static let liveSoundAway = DispatchQueue(
        label: "app.blazeviewer.live-sound", qos: .userInitiated, attributes: .concurrent)

    /// Speak descriptions (task #159): one synthesizer for the app, so a new description
    /// cuts off the last one instead of talking over it. On-device voices only: nothing
    /// leaves the Mac.
    @ObservationIgnored private let speechSynthesizer = AVSpeechSynthesizer()

    /// Speak a description, answer or error the core handed over (already plain text). With
    /// VoiceOver running, hand it to VoiceOver as an announcement instead, so a blind user
    /// hears it in their own screen-reader voice and rate rather than a second voice talking
    /// over VoiceOver. Otherwise use the system voice, honoring the user's Spoken Content
    /// settings (`prefersAssistiveTechnologySettings`).
    private func speakDescription(_ text: String) {
        speechSynthesizer.stopSpeaking(at: .immediate)
        guard !text.isEmpty else { return }
        if NSWorkspace.shared.isVoiceOverEnabled {
            NSAccessibility.post(
                element: NSApp as Any,
                notification: .announcementRequested,
                userInfo: [
                    .announcement: text,
                    .priority: NSAccessibilityPriorityLevel.high.rawValue,
                ])
            return
        }
        let utterance = AVSpeechUtterance(string: text)
        utterance.prefersAssistiveTechnologySettings = true
        speechSynthesizer.speak(utterance)
    }

    private func startLiveAudio(path: String, atSecs: Double) {
        stopLiveAudio()
        guard core.current_photo_is_elsewhere() else {
            liveAudio = try? AVAudioPlayer(contentsOf: .media(path))
            liveAudio?.currentTime = max(0, atSecs)
            liveAudio?.play()
            return
        }
        // Opening it can take a while there, so it joins the motion wherever that is by then (task #322).
        struct Opened: @unchecked Sendable { let player: AVAudioPlayer? }
        let ask = liveAudioAsk
        Self.liveSoundAway.async {
            let opened = Opened(player: try? AVAudioPlayer(contentsOf: .media(path)))
            opened.player?.prepareToPlay()
            DispatchQueue.main.async { [weak self] in
                guard let self, self.liveAudioAsk == ask, let player = opened.player else { return }
                player.currentTime = self.core.live_sound_at()
                if self.core.live_sound_runs() { player.play() }
                self.liveAudio = player
            }
        }
    }

    private func stopLiveAudio() {
        liveAudioAsk += 1  // whatever is being opened comes too late
        liveAudio?.stop()
        liveAudio = nil
    }

    /// `CoreEffect::PlayVideo` (task 79.9): open the clip in a native `AVPlayer` and
    /// present it over the canvas. Replaces any prior player. The `AVPlayerLayer` shows
    /// only once its first frame is ready — the wgpu poster holds until then.
    private func playNativeVideo(path: String, sessionId: UInt64, muted: Bool, startSecs: Double) {
        nativeVideo?.stop()
        nativeVideo = nil
        guard let canvas = canvasView else {
            log("PlayVideo: no canvas view to present into")
            return
        }
        resetVideoControls() // start the new clip's scrubber at 0, not the last clip's spot
        nativeVideo = NativeVideoPlayer(
            url: .media(path), muted: muted, sessionId: sessionId,
            scaleMode: core.menu_state().scale, canvas: canvas, model: self, startSecs: startSecs)
    }

    /// `CoreEffect::PlaySampleBuffer` (video-overhaul Phase 3): open the clip in the
    /// sample-buffer presenter — FFmpeg (Rust) demuxes the container `AVPlayer` can't
    /// open, and the compressed packets feed an `AVSampleBufferDisplayLayer` (system
    /// decode + DoVi/HDR). The container input was stashed Rust-side by the effect; the
    /// presenter's `DemuxReader` opens it off the main actor via `open_stashed_demux`.
    private func playSampleBufferVideo(sessionId: UInt64, muted: Bool, startSecs: Double) {
        nativeVideo?.stop()
        nativeVideo = nil
        sampleBufferVideo?.stop()
        sampleBufferVideo = nil
        guard let canvas = canvasView else {
            log("PlaySampleBuffer: no canvas view to present into")
            return
        }
        resetVideoControls()
        sampleBufferVideo = SampleBufferPresenter(
            sessionId: sessionId, scaleMode: core.menu_state().scale, muted: muted,
            startSecs: startSecs, canvas: canvas, model: self)
    }

    /// `CoreEffect::PlayVideoBytes` (macOS archive video, task #30): the core stashed the
    /// entry's in-RAM container bytes — pull them once and open an `AVPlayer` backed by a
    /// resource loader that serves them on demand (never written to disk; privacy #2).
    private func playNativeVideoBytes(
        name: String, sessionId: UInt64, muted: Bool, startSecs: Double
    ) {
        nativeVideo?.stop()
        nativeVideo = nil
        guard let canvas = canvasView else {
            log("PlayVideoBytes: no canvas view to present into")
            return
        }
        let data = core.take_pending_video_bytes().shared
        guard !data.isEmpty else {
            log("PlayVideoBytes: no bytes stashed for \(name)")
            return
        }
        resetVideoControls()
        nativeVideo = NativeVideoPlayer(
            data: data, name: name, muted: muted, sessionId: sessionId,
            scaleMode: core.menu_state().scale, canvas: canvas, model: self, startSecs: startSecs)
    }

    /// `CoreEffect::PlayLibraryVideo` (task #88): ask Photos for the video, then play it like any
    /// other. The photo stays up with the loading pie until the first picture. `again`: Photos has
    /// handed over an item that never got there.
    private func playLibraryVideo(
        id: String, motion: Bool, mayDownload: Bool, sessionId: UInt64, startSecs: Double,
        again: Bool = false
    ) {
        libraryFilm?.cancel()
        libraryFilm = nil
        nativeVideo?.stop()
        nativeVideo = nil
        resetVideoControls()
        // The second try of this one leaves the next slide's alone.
        let ahead = again ? nil : filmAhead
        if !again { filmAhead = nil }
        var again = again
        let play = { [weak self] (found: LibraryFilm.Found) in
            guard let self else { return }
            self.libraryFilm = nil
            guard let canvas = self.canvasView else { return }
            let menu = self.core.menu_state()
            // As it is now: Photos may have taken a while, and M works meanwhile.
            let muted = menu.mute_live_audio
            switch found {
            case .video(let item, let warm):
                let player = NativeVideoPlayer(
                    item: item, loader: nil, muted: muted, sessionId: sessionId,
                    scaleMode: menu.scale, canvas: canvas, model: self, startSecs: startSecs,
                    streamed: true, warm: warm)
                self.nativeVideo = player
                // The core said so before there was a player.
                player.setSpeed(self.core.playback_speed())
                player.expectFirstPicture(again: again, hurried: self.core.slide_plays()) { [weak self, weak player] next in
                    guard let self, let player, self.nativeVideo === player else { return }
                    if next == .askAgain {
                        return self.playLibraryVideo(
                            id: id, motion: motion, mayDownload: mayDownload, sessionId: sessionId,
                            startSecs: startSecs, again: true)
                    }
                    self.nativeVideoFailed(
                        sessionId, error: "Couldn’t play this video: nothing came from iCloud",
                        recoverable: false)
                }
            case .film(let data):
                self.nativeVideo = NativeVideoPlayer(
                    data: data, name: "film.mov", muted: muted, sessionId: sessionId,
                    scaleMode: menu.scale, canvas: canvas, model: self)
            case .repeated(let item, let loader):
                let player = NativeVideoPlayer(
                    item: item, loader: loader, muted: true, sessionId: sessionId,
                    scaleMode: menu.scale, canvas: canvas, model: self)
                player.letsDisplaySleep()
                self.nativeVideo = player
            case .nothing(let why):
                let what = motion ? "Couldn’t get this Live Photo’s video" : "Couldn’t get this video"
                self.nativeVideoFailed(
                    sessionId, error: why.map { "\(what): \($0)" } ?? what, recoverable: false)
            }
            self.kick()
        }
        if let ahead, ahead.id == id, ahead.motion == motion {
            switch ahead.handOver(mayDownload: mayDownload) {
            case .here(.nothing(let why), _):
                // Not while the core is still at it.
                DispatchQueue.main.async { play(.nothing(why)) }
                return
            case .here(let found, let second):
                again = second
                return play(found)
            case .coming(let film):
                film.isWanted(by: sessionId, answer: play)
                libraryFilm = film
                return
            case .none: break
            }
        }
        ahead?.cancel()
        libraryFilm = requestFilm(
            id: id, motion: motion, mayDownload: mayDownload, sessionId: sessionId, again: again,
            answer: play)
    }

    private func requestFilm(
        id: String, motion: Bool, mayDownload: Bool, sessionId: UInt64, again: Bool,
        answer: @escaping (LibraryFilm.Found) -> Void
    ) -> LibraryFilm? {
        // A folder that plays a library, in test builds only.
        let file = core.pretend_film(id, motion).toString()
        guard file.isEmpty else {
            if motion, file.contains("loop") {
                Task { if let found = await PretendStream.repeated(file) { answer(found) } }
            } else {
                answer(.video(PretendStream.item(file, again: again), nil))
            }
            return nil
        }
        return LibraryFilm(
            id: id, motion: motion, mayDownload: mayDownload, sessionId: sessionId, answer: answer)
    }

    /// `CoreEffect::PrepareLibraryVideo` (task #217). Without an id, none is wanted any more.
    private func prepareLibraryVideo(id: String, motion: Bool, mayDownload: Bool) {
        filmAhead?.cancel()
        filmAhead = nil
        guard !id.isEmpty else { return }
        filmAhead = FilmAhead(id: id, motion: motion, mayDownload: mayDownload) {
            [weak self] again, answer in
            self?.requestFilm(
                id: id, motion: motion, mayDownload: mayDownload, sessionId: 0, again: again,
                answer: answer)
        }
    }

    /// `CoreEffect::RequestVideoPoster` (macOS archive-video posters, task #30): pull the
    /// entry's in-RAM bytes, grab a frame with `AVAssetImageGenerator` off the same
    /// resource-loader asset playback uses, convert to RGBA8, and hand it to the core, which
    /// uploads it into the resident ring (replacing the placeholder). Off the event loop:
    /// the frame decode is async; only the quick byte copy + asset build run here.
    private func generateArchivePoster(
        requestId: UInt64, item: UInt64, name: String, maxEdge: UInt32
    ) {
        let data = core.take_pending_poster_bytes(requestId).shared
        guard !data.isEmpty else { return }
        let deck = core.deck_of_details()  // another one may be open by the time there's an answer
        let loader = ArchiveVideoLoader(data: data, name: name)
        let asset = loader.makeAsset()
        // Poster: brightness-walk a few candidate times off the main thread; deliver the
        // first bright-enough frame (falling back to the last one so a dark clip still gets
        // *a* poster — parity with the Rust loose-file walk, POSTER_LUMA_MIN = 0.10).
        Task.detached { [weak self] in
            let gen = AVAssetImageGenerator(asset: asset)
            gen.appliesPreferredTrackTransform = true  // upright (rotation baked in)
            gen.requestedTimeToleranceBefore = CMTime(seconds: 1.0, preferredTimescale: 600)
            gen.requestedTimeToleranceAfter = CMTime(seconds: 1.0, preferredTimescale: 600)
            var fallback: (w: Int, h: Int, data: Data)?
            for secs in [0.5, 2.0, 5.0] {  // times past the clip's end just fail → skipped
                let time = CMTime(seconds: secs, preferredTimescale: 600)
                guard let cg = try? await gen.image(at: time).image,
                    let poster = CoreModel.cgImageToRGBA(cg, maxEdge: Int(maxEdge))
                else { continue }
                if CoreModel.meanLuma(poster.data) > 0.10 {
                    await self?.deliverArchivePoster(requestId: requestId, item: item, poster: poster)
                    _ = loader
                    return
                }
                fallback = poster
            }
            if let fb = fallback {
                await self?.deliverArchivePoster(requestId: requestId, item: item, poster: fb)
            }
            _ = loader  // retain the resource loader until generation completes
        }

        // Metadata: probe the stream facts (codec/fps/duration/audio) for the inspector,
        // off-actor via the async load APIs, then hand them to the core.
        Task.detached { [weak self] in
            guard let track = try? await asset.loadTracks(withMediaType: .video).first else {
                _ = loader
                return
            }
            let fps = (try? await track.load(.nominalFrameRate)) ?? 0
            let formats = (try? await track.load(.formatDescriptions)) ?? []
            let codec =
                formats.first.map { CoreModel.fourccName(CMFormatDescriptionGetMediaSubType($0)) }
                ?? "Video"
            let durSecs = (try? await asset.load(.duration)).map { CMTimeGetSeconds($0) } ?? 0
            let hasAudio = !(((try? await asset.loadTracks(withMediaType: .audio)) ?? []).isEmpty)
            let durMs = Int64((durSecs.isFinite && durSecs > 0) ? durSecs * 1000 : -1)
            let fpsMilli = UInt32(max(0, (Double(fps) * 1000).rounded()))
            await self?.deliverArchiveVideoMeta(
                deck: deck, item: item, codec: codec, fpsMilli: fpsMilli, durationMs: durMs, hasAudio: hasAudio)
            _ = loader
        }
    }

    /// `CoreEffect::GrabVideoFrame` (task #295): the frame of a library's video that's on screen, for a
    /// description. An answer without pixels says that there won't be one.
    private func grabVideoFrame(
        requestId: UInt64, sessionId: UInt64, atSecs: Double, maxEdge: UInt32
    ) {
        let player = nativeVideo.flatMap { $0.sessionId == sessionId ? $0 : nil }
        guard let source = player?.frameSource else {
            // Not while the core is still at it.
            return DispatchQueue.main.async { [weak self] in
                self?.deliverVideoFrame(requestId: requestId, frame: nil)
            }
        }
        Task.detached { [weak self] in
            let time = CMTime(seconds: atSecs, preferredTimescale: 60_000)
            let image = await NativeVideoPlayer.frame(of: source, at: time, maxEdge: Int(maxEdge))
            let frame = image.flatMap { CoreModel.cgImageToRGBA($0, maxEdge: Int(maxEdge)) }
            await self?.deliverVideoFrame(requestId: requestId, frame: frame)
        }
    }

    @MainActor private func deliverVideoFrame(
        requestId: UInt64, frame: (w: Int, h: Int, data: Data)?
    ) {
        guard let frame else {
            core.library_frame_ready(requestId, 0, 0, 0, 0)
            return kick()
        }
        frame.data.withUnsafeBytes { raw in
            core.library_frame_ready(
                requestId, UInt32(frame.w), UInt32(frame.h),
                UInt(bitPattern: raw.baseAddress), UInt(raw.count))
        }
        kick()
    }

    /// Hand a generated archive-video poster to the core (main actor): copy the RGBA8 into
    /// the resident ring and kick the pump so the next tick uploads it.
    @MainActor private func deliverArchivePoster(
        requestId: UInt64, item: UInt64, poster: (w: Int, h: Int, data: Data)
    ) {
        poster.data.withUnsafeBytes { raw in
            core.video_poster_ready(
                requestId, item, UInt32(poster.w), UInt32(poster.h),
                UInt(bitPattern: raw.baseAddress), UInt(raw.count))
        }
        kick()
    }

    /// Hand an archive-video's probed stream facts to the core (main actor) for the inspector.
    @MainActor private func deliverArchiveVideoMeta(
        deck: UInt64, item: UInt64, codec: String, fpsMilli: UInt32, durationMs: Int64, hasAudio: Bool
    ) {
        core.archive_video_meta_ready(deck, item, codec, fpsMilli, durationMs, hasAudio)
        kick()
    }

    /// Mean luma (0…1) of an RGBA8 buffer, sampled every 8th pixel — the black-lead-in
    /// gate for the poster walk (matches `blaze_decode`'s `mean_luma_rgba8` stride + range).
    nonisolated private static func meanLuma(_ data: Data) -> Double {
        data.withUnsafeBytes { (raw: UnsafeRawBufferPointer) -> Double in
            let p = raw.bindMemory(to: UInt8.self)
            var sum = 0.0
            var n = 0
            var i = 0
            let step = 8 * 4
            while i + 2 < p.count {
                sum += (Double(p[i]) + Double(p[i + 1]) + Double(p[i + 2])) / 3.0 / 255.0
                n += 1
                i += step
            }
            return n > 0 ? sum / Double(n) : 0
        }
    }

    /// A CoreMedia FourCC video subtype → display codec name (matches the Rust
    /// `codec_name_from_fourcc` labels). Unknown → "Video".
    nonisolated private static func fourccName(_ cc: FourCharCode) -> String {
        let b = [
            UInt8((cc >> 24) & 0xff), UInt8((cc >> 16) & 0xff),
            UInt8((cc >> 8) & 0xff), UInt8(cc & 0xff),
        ]
        switch String(bytes: b, encoding: .ascii) {
        case "avc1", "avc3": return "H.264"
        case "hvc1", "hev1": return "HEVC"
        case "av01": return "AV1"
        case "vp09": return "VP9"
        case "vp08": return "VP8"
        case "mp4v": return "MPEG-4"
        case "mjpg", "jpeg": return "Motion JPEG"
        case "apch", "apcn", "apcs", "apco", "ap4h", "ap4x": return "ProRes"
        default: return "Video"
        }
    }

    /// A `CGImage` → straight RGBA8 (`w*h*4`), fitted so the long edge ≤ `maxEdge` (the
    /// decode-fit target), matching what the Rust poster path hands the ring.
    nonisolated private static func cgImageToRGBA(_ cg: CGImage, maxEdge: Int) -> (w: Int, h: Int, data: Data)?
    {
        let (srcW, srcH) = (cg.width, cg.height)
        guard srcW > 0, srcH > 0 else { return nil }
        var (w, h) = (srcW, srcH)
        let longEdge = max(srcW, srcH)
        if maxEdge > 0, longEdge > maxEdge {
            let s = Double(maxEdge) / Double(longEdge)
            w = max(1, Int((Double(srcW) * s).rounded()))
            h = max(1, Int((Double(srcH) * s).rounded()))
        }
        let bytesPerRow = w * 4
        var buf = Data(count: bytesPerRow * h)
        let ok = buf.withUnsafeMutableBytes { raw -> Bool in
            guard
                let ctx = CGContext(
                    data: raw.baseAddress, width: w, height: h, bitsPerComponent: 8,
                    bytesPerRow: bytesPerRow, space: CGColorSpaceCreateDeviceRGB(),
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            else { return false }
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        return ok ? (w, h, buf) : nil
    }

    /// Re-lay-out the native video layer against the current canvas bounds (resize /
    /// fullscreen / display move). The player owns the frame/gravity math.
    func relayoutNativeVideo() {
        nativeVideo?.relayout()
        sampleBufferVideo?.relayout()
    }

    /// The theme-aware letterbox/background fill (sRGB) photos use — the video container's
    /// background, so a letterboxed / Original video sits on the user's chosen background.
    var videoLetterboxCGColor: CGColor {
        let rgb = core.effective_letterbox_rgb()
        return CGColor(
            srgbRed: CGFloat((rgb >> 16) & 0xFF) / 255,
            green: CGFloat((rgb >> 8) & 0xFF) / 255,
            blue: CGFloat(rgb & 0xFF) / 255,
            alpha: 1)
    }
    /// Last letterbox value pushed to the canvas and the video container, so the pump repaints it only on a
    /// real change (a theme switch / a Settings edit), not every tick.
    @ObservationIgnored private var lastLetterbox: UInt32 = 0xFFFF_FFFF

    /// Player → model: the scrubber's position/duration/playing (task 79.9 phase 5).
    /// Session-gated. Formats the time labels; the fraction drives the bar + knob.
    func updateVideoProgress(_ sessionId: UInt64, elapsed: Double, total: Double, playing: Bool) {
        guard nativeVideo?.sessionId == sessionId || sampleBufferVideo?.sessionId == sessionId
        else { return }
        // Feed the core's session-only resume map (task #94.2): the core keeps no native
        // clock, so this ~20 Hz report is where "where you left off" comes from. Cheap +
        // session-gated core-side; a near-start/end position is forgotten there.
        core.native_video_progress(sessionId, elapsed, total)
        refreshChapters(duration: total)
        // The fraction updates ~20 Hz to track the real playhead (no animation — that lagged
        // a sample behind and jumped forward on pause). The labels change ~1 Hz, so guard
        // them to avoid needless re-renders at the fraction's rate.
        let reported = total > 0 ? min(1.0, max(0.0, elapsed / total)) : 0.0
        // Scrubber pin (plan §H3): while a sample-buffer seek is settling, hold the target on
        // BOTH knob and time so they agree, and don't let a pre-seek report snap them back.
        // Clear when the real playhead reaches the target — an absolute ~0.5 s window, which
        // is **direction-independent**. (The old `reported >=/<= target` direction test was
        // fragile: a scrubber click fires two seeks and the 2nd recomputed direction against
        // the already-pinned target, flipping a BACKWARD seek to "forward", clearing the pin
        // early, and flashing the knob to the old position — owner, 2026-07-15.)
        if let target = pendingSeekTarget, total > 0 {
            if abs(elapsed - target * total) <= 0.5 { pendingSeekTarget = nil }
        }
        if let target = pendingSeekTarget {
            videoFraction = target
            let e = Self.formatTime(target * total)
            if e != videoElapsed { videoElapsed = e }
        } else {
            videoFraction = reported
            let e = Self.formatTime(elapsed)
            if e != videoElapsed { videoElapsed = e }
        }
        let t = total > 0 ? Self.formatTime(total) : ""
        if t != videoTotal { videoTotal = t }
        if playing != videoPlaying { videoPlaying = playing }
    }

    func setNativeChapters(_ session: UInt64, _ marks: [MovieChapter]) {
        guard nativeVideo?.sessionId == session, !marks.isEmpty else { return }
        let input = new_chapter_input()
        for mark in marks { input.add_chapter(mark.seconds, mark.title) }
        core.set_native_chapters(session, input)
        refreshChapters()
    }

    func chapterLabel(at seconds: Double) -> String? {
        let index = Int(core.chapter_at(seconds))
        return chapters.indices.contains(index) ? chapters[index].label(index: index) : nil
    }

    var discMenuID: UInt64 { core.disc_menu_id() }
    var extrasStart: Int { Int(core.disc_extras_start()) }
    func discTitleRows() -> [TrackRow] {
        let current = Int(core.current_disc_title())
        return (0..<Int(core.disc_title_count())).map { i in
            TrackRow(id: i, label: core.disc_title_label(UInt(i)).toString(), active: i == current)
        }
    }

    func playDiscTitle(deck: UInt64, row: Int) {
        guard row >= 0 else { return }
        core.play_disc_title(deck, UInt(row))
        kick()
        drainEffects()
    }

    func chapterMenuLabel(_ index: Int) -> String {
        core.chapter_menu_label(UInt(index)).toString()
    }

    var activeChapter: Int { Int(core.chapter_index()) }
    var chapterSessionID: UInt64 { core.video_controls_session_id() }
    var chapterMenuID: UInt64 { core.chapter_menu_id() }
    var chaptersLoading: Bool { core.chapters_loading() }

    // Only a selection made over a poster opens a new player. The session ID
    // also covers a deferred PlayVideoBytes effect for an archive entry.
    @ObservationIgnored private(set) var chapterLaunchSession: UInt64 = 0

    func selectChapter(session: UInt64, row: Int) {
        guard row >= 0 else { return }
        let fromPoster = chapterSessionID == 0
        core.jump_chapter(session, UInt(row))
        if fromPoster { chapterLaunchSession = chapterSessionID }
        kick()
        drainEffects()
        refreshChapters()
    }

    /// Snapshot once per poster catalog or player session. A late
    /// result must never move the scrubber underneath a held pointer.
    func refreshChapters(duration: Double? = nil) {
        if let duration, duration.isFinite, duration != chapterDuration { chapterDuration = duration }
        let count = Int(core.chapter_count())
        if count == 0 && chapters.isEmpty { return }
        let session = chapterMenuID
        if chapterSession != session || chapters.count != count {
            chapterSession = session
            chapters = (0..<count).map { row in
                MovieChapter(seconds: core.chapter_seconds(UInt(row)), title: core.chapter_title(UInt(row)).toString())
            }
        }
        let previous = core.can_step_chapter(false)
        let next = core.can_step_chapter(true)
        if previous != canPreviousChapter { canPreviousChapter = previous }
        if next != canNextChapter { canNextChapter = next }
    }

    /// A fresh video must never inherit the previous clip's position.
    private func resetVideoControls() {
        chapterSession = 0
        chapters = []
        chapterDuration = 0
        canNextChapter = false
        canPreviousChapter = false
        videoElapsed = "0:00"
        videoTotal = ""
        videoFraction = 0
        videoPlaying = false
        pendingSeekTarget = nil  // a fresh clip cancels any settling-seek pin (plan §H3)
    }

    /// The session-backed (FFmpeg, task #84 §8) twin of `updateVideoProgress`: the pump
    /// polls the core's session clock while a session is active. Same change-guards so
    /// the ~1 Hz labels don't re-render at the pump's rate.
    private func updateSessionVideoProgress() {
        let elapsed = core.video_session_elapsed_secs()
        let total = core.video_session_duration_secs()
        refreshChapters(duration: total)
        videoFraction = total > 0 ? min(1.0, max(0.0, elapsed / total)) : 0.0
        let e = Self.formatTime(elapsed)
        if e != videoElapsed { videoElapsed = e }
        let t = total > 0 ? Self.formatTime(total) : ""
        if t != videoTotal { videoTotal = t }
        let playing = core.video_session_playing()
        if playing != videoPlaying { videoPlaying = playing }
    }

    /// Tell the waveform where it is, and how fast it goes by.
    @discardableResult private func followWaveform() -> WaveformViewFfi {
        let view = core.waveform_view()
        waveformStrip?.follow(waveformPlace(view))
        return view
    }

    private func waveformPlace(_ view: WaveformViewFfi) -> WaveformPlace {
        WaveformPlace(
            key: core.waveform_key(), strip: CGFloat(view.strip), line: view.has_line ? CGFloat(view.line) : nil,
            speed: CGFloat(view.speed))
    }

    /// Where the waveform is right now.
    func waveformPlaceOfCore() -> WaveformPlace { waveformPlace(core.waveform_view()) }

    /// The strip that's to be drawn: how wide it is, its chapters, and the times below it.
    func waveformStripOfCore() -> (key: UInt64, width: CGFloat, marks: [CGFloat], times: [(CGFloat, String)]) {
        let texts = core.waveform_times().map { $0.as_str().toString() }
        let times = zip(core.waveform_time_places().map { CGFloat($0) }, texts)
        return (
            core.waveform_key(), CGFloat(core.waveform_width()), core.waveform_marks().map { CGFloat($0) }, Array(times))
    }

    /// Painted by the core, in this color if it has none of its own.
    func waveformPicture(rows: Int, played: Bool, color: NSColor, strong: (Double, Double), dark: Bool) -> CGImage? {
        let alpha = color.alphaComponent
        let part = { (c: CGFloat) in UInt32((min(max(c, 0), 1) * 255).rounded()) }
        let packed = part(color.redComponent) << 16 | part(color.greenComponent) << 8 | part(color.blueComponent)
        let pixels = Array(core.waveform_picture(
            UInt(rows), played, packed, Float(strong.0 * alpha), Float(strong.1 * alpha), dark))
        let width = pixels.count / 4 / max(rows, 1)
        guard width > 0, let data = CGDataProvider(data: Data(pixels) as CFData),
            let space = CGColorSpace(name: CGColorSpace.sRGB)
        else { return nil }
        return CGImage(
            width: width, height: rows, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4, space: space,
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue), provider: data, decode: nil,
            shouldInterpolate: true, intent: .defaultIntent)
    }

    func zoomWaveform(closer: Bool) {
        core.waveform_zoom(closer)
        kick()
        drainEffects()
    }

    func goBackInWaveform() {
        core.waveform_go_back()
        kick()
        drainEffects()
    }

    func scrubVideo(_ step: MovieScrub.Step) {
        switch step {
        case .press(let fraction): seekVideoFraction(fraction, held: true)
        case .preview(let fraction): seekVideoFraction(fraction, preview: true, held: true)
        case .land(let fraction):
            seekVideoFraction(fraction)
            setNativeScrubbing(false)
        case .release:
            setNativeScrubbing(false)
            // Native players already have their final seek. The session
            // also needs mouse-up to resume audio without a second seek.
            if sessionVideoActive {
                core.end_video_scrub()
                kick()
            }
        }
    }

    func seekVideoFraction(_ fraction: Double, preview: Bool = false, held: Bool = false) {
        if held { setNativeScrubbing(true) }
        if let nv = nativeVideo {
            nv.seek(toFraction: fraction)  // AVPlayer owns its clock; no pin (plan §H3)
        } else if let sbv = sampleBufferVideo {
            // Pin the scrubber to the target until the seek visually lands (plan §H3), so a
            // pre-seek progress report can't snap the knob back. The latest seek wins.
            pendingSeekTarget = fraction
            videoFraction = fraction
            sbv.seek(toFraction: fraction)
        } else if sessionVideoActive {
            core.video_scrub_fraction(Float(fraction), preview, held)
            kick()
            drainEffects()
        }
    }

    /// The current item's video-layer placement (physical px, top-left origin) — the
    /// still renderer's geometry, so the `AVPlayerLayer` tracks Fit/Fill/Original + zoom +
    /// pan + rotation like a photo. `NativeVideoPlayer.relayout()` consumes it.
    func videoPlacement() -> VideoPlacementFfi {
        core.video_placement()
    }

    func measureMovieBar(_ frame: CGRect, edge: CGFloat) {
        guard videoControlsVisible else { return }
        core.set_movie_bar_bounds(Float(frame.minX), Float(frame.maxX), Float(frame.height + edge + 8))
    }

    func videoBarHoverChanged(_ over: Bool) {
        videoBarHovered = over
        updateVideoBarHold()
    }

    func scrubbingChanged(_ active: Bool) {
        scrubChapterButtons = active ? chapterButtons : nil
        updateVideoBarHold()
    }

    /// Somebody clicks, and nothing has heard it yet. Anywhere in the viewer's half it gives the viewer the keys: the photo, the playback bar, a book's arrows, a card or a panel.
    /// One rule here, as each new button forgot it (the owner, 2027-01-02). The toolbar goes by a rule of its own ([`browse_gives_way_to`]).
    func pressed(in window: NSWindow?, at point: NSPoint) {
        guard browse.state.hasKeys, let canvas = canvasView, let window, window === canvas.window, !canvas.isInToolbar(point) else { return }
        // The card of the selected file is the list's: its button opens that file.
        let down = (window.contentView?.bounds.height ?? 0) - point.y
        if otherCard != nil, otherCardFrame.contains(CGPoint(x: point.x, y: down)) { return }
        // The edge that Browse is made wider with isn't the viewer's.
        let half = canvas.bounds.insetBy(dx: ResizeEdge.outside, dy: 0)
        if half.contains(canvas.convert(point, from: nil)) { browse.leave() }
    }

    func pickerOpenChanged(_ open: Bool) {
        videoPickerOpen = open
        updateVideoBarHold()
    }

    func releaseVideoBar() {
        // Focus loss or removing the bar can cancel a drag without mouse-up.
        setNativeScrubbing(false)
        guard videoBarInUse else { return }
        videoBarHovered = false
        scrubChapterButtons = nil
        videoPickerOpen = false
        updateVideoBarHold()
    }

    private func updateVideoBarHold() {
        core.set_video_controls_held(videoBarInUse)
        kick()
    }

    /// The playback row's play/pause button — same path as `P` / the toolbar.
    func toggleVideoPlay() {
        menuAction("play_pause")
    }

    /// The subtitle track picker's rows (task #99), pulled **fresh**.
    ///
    /// Read at the moment the surface opens rather than pushed and cached: the list is
    /// per-file, and a cached one is a list that is wrong exactly when the user navigates.
    /// The core snapshots it so the rows can't shift between the count and the labels.
    func subtitleTrackRows() -> [TrackRow] {
        core.subtitle_picker_refresh()
        let n = Int(core.subtitle_track_count())
        return (0..<n).map { i in
            TrackRow(
                id: i,
                label: core.subtitle_track_label(UInt(i)).toString(),
                active: core.subtitle_track_active(UInt(i))
            )
        }
    }

    /// Has the shared audio, subtitle and chapter catalog landed for the video on screen? `false` = still reading, which is
    /// **not** the same answer as "this file has no subtitle tracks" and must not be drawn
    /// as one.
    var trackCatalogReady: Bool { core.subtitle_tracks_known() }

    /// Only a movie owns the playback controls. The ID survives hiding the
    /// info line and reaching Replay. A Live Photo keeps the photo interface.
    var videoShowing: Bool { core.video_controls_session_id() != 0 }
    /// The same without songs, which have the controls but no tracks.
    var movieShowing: Bool { videoShowing && !core.song_showing() }

    // MARK: - The audio track picker (task #99)

    /// The Playback ▸ Audio rows, pulled fresh — same per-file reasoning as the subtitle
    /// flyout: read at open, never cached.
    ///
    /// **The order here is the fix, not a detail.** The rows are built first, then what is
    /// playing is resolved *into* one of them. Resolving earlier — when the player opened —
    /// could not work: the row list needs the track catalog, whose probe is still in flight
    /// at that moment, so the lookup ran against an empty list, concluded "nothing is
    /// playing", and stuck there. The menu then had no tick until you picked a track by
    /// hand. Both halves only exist together at menu-open, so that is where they are joined.
    func audioTrackRows() -> [TrackRow] {
        core.audio_picker_refresh()
        resolveActiveAudioRow()
        let n = Int(core.audio_track_count())
        return (0..<n).map { i in
            TrackRow(
                id: i,
                label: core.audio_track_label(UInt(i)).toString(),
                active: core.audio_track_active(UInt(i))
            )
        }
    }

    /// Ask whichever presenter owns this file what it is playing, and tick that row.
    ///
    /// Each route answers in its own currency and on its own schedule: the sample-buffer
    /// and Session routes cache a raw stream index (their decoders live behind a serial
    /// queue, so they cannot be asked synchronously), while AVPlayer's current selection
    /// is readable on the spot. All resolve to a row only here, against rows that
    /// definitely exist.
    private func resolveActiveAudioRow() {
        if let sbv = sampleBufferVideo {
            reportActiveAudioStream(sbv.activeAudioStream)
        } else if let nv = nativeVideo {
            reportActiveAudioRow(nv.currentAudioRow())
        } else if let sa = sessionAudio {
            reportActiveAudioStream(sa.activeAudioStream)
        } else {
            reportActiveAudioRow(-1)
        }
    }

    /// Row `i`'s FFmpeg stream index, or `-1` — the sample-buffer route's currency.
    func audioRowFfStream(_ i: Int) -> Int { Int(core.audio_track_ff_stream(UInt(i))) }

    /// Row `i`'s serialized `AVMediaSelectionOption`, or `nil` — AVPlayer's currency.
    func audioRowAvPlist(_ i: Int) -> Data? {
        let v = core.audio_track_av_plist(UInt(i))
        let n = Int(v.len())
        guard n > 0 else { return nil }
        // One bulk copy off the RustVec's buffer — a per-byte `get` would be O(n) FFI calls
        // for a plist that can run to hundreds of bytes, on every menu open.
        return Data(UnsafeBufferPointer(start: v.as_ptr(), count: n))
    }

    /// The picker row whose stored property list equals `plist`, or `-1` — how the AVPlayer
    /// route turns a live selection back into a row.
    func audioRowMatching(plist: Data) -> Int {
        let n = Int(core.audio_track_count())
        for i in 0..<n where audioRowAvPlist(i) == plist { return i }
        return -1
    }

    /// The sample-buffer route reports the container stream index it is playing; find its
    /// row and tell the core. `nil`/no match ticks nothing, which is the honest answer.
    func reportActiveAudioStream(_ stream: Int?) {
        guard let stream else {
            reportActiveAudioRow(-1)
            return
        }
        let n = Int(core.audio_track_count())
        for i in 0..<n where audioRowFfStream(i) == stream {
            reportActiveAudioRow(i)
            return
        }
        reportActiveAudioRow(-1)
    }

    /// Report which row is **actually playing** (`-1` = unknown). The tick's only source.
    func reportActiveAudioRow(_ row: Int) {
        core.set_active_audio_row(Int64(row))
    }

    /// Report a switch's outcome — the core toasts only when `ok`.
    func audioTrackSwitched(row: Int, ok: Bool) {
        core.audio_track_switched(UInt(row), ok)
        kick()
    }

    /// Route the selection to whichever presenter owns this file.
    func selectAudioTrack(_ row: Int) {
        guard row >= 0 else { return }
        if core.choose_poster_audio(UInt(row)) {
            kick()
            return
        }
        if let sbv = sampleBufferVideo {
            sbv.selectAudioTrack(row: row)
        } else if let nv = nativeVideo {
            nv.selectAudioTrack(row: row)
        } else if let sa = sessionAudio {
            // The Session route's currency is the FFmpeg stream index, end-to-end
            // (macos-video-smoothness §2). A row with no ff-stream is a refusal —
            // the tick must not move on a switch that cannot happen.
            let stream = audioRowFfStream(row)
            guard stream >= 0 else {
                audioTrackSwitched(row: row, ok: false)
                return
            }
            sa.switchTrack(
                ffStream: stream, pictureAt: core.video_clip_secs()
            ) { [weak self, weak sa] ok in
                MainActor.assumeIsolated {
                    // A stale callback (the video changed mid-switch) must not
                    // touch the tick or toast for whatever plays now.
                    guard let self, let sa, self.sessionAudio === sa else { return }
                    // Refresh the tick from what is ACTUALLY playing first — on a
                    // refusal that is the old track, on a stale pick the decoder's
                    // policy choice; never the request (same rule as the
                    // sample-buffer route).
                    self.reportActiveAudioStream(sa.activeAudioStream)
                    self.audioTrackSwitched(row: row, ok: ok)
                }
            }
        }
    }

    /// Apply a picker row — the index into whatever `subtitleTrackRows()` last returned.
    func selectSubtitleTrack(_ row: Int) {
        core.select_subtitle_track(UInt(row))
        kick()
    }

    /// `m:ss` under an hour, `h:mm:ss` above — mirrors the core's `format_video_duration`.
    static func formatTime(_ seconds: Double) -> String {
        let t = Int(seconds.rounded())
        let (h, m, s) = (t / 3600, (t % 3600) / 60, t % 60)
        return h > 0 ? String(format: "%d:%02d:%02d", h, m, s) : String(format: "%d:%02d", m, s)
    }

    // ── Native video callbacks (task 79.9 phase 2): the player reports its authoritative
    //    state back so the core proxy advances (P/toolbar pause/resume/replay, failures).
    //    Same drain pattern as menuAction — the core may emit effects (a toast, StopVideo).
    func nativeVideoOpened(_ sessionId: UInt64, durationMs: Int64, hasAudio: Bool) {
        core.native_video_opened(sessionId, durationMs, hasAudio)
        kick()
        drainEffects()
    }
    func nativeVideoStateChanged(_ sessionId: UInt64, state: UInt8) {
        core.native_video_state_changed(sessionId, state)
        kick()
        drainEffects()
        // Re-sync the toolbar Play glyph: unlike an animation (whose pump ticks
        // continuously and keeps syncToolbar running), a video's play/pause is an
        // isolated state change — without this the button only reflects motion_playing()
        // on the next unrelated event (a key press), so it never re-lights after a pause.
        syncToolbar()
    }
    func nativeVideoEnded(_ sessionId: UInt64) {
        core.native_video_ended(sessionId)
        pendingSeekTarget = nil  // EOS clears any settling-seek pin (plan §H3)
        kick()
        drainEffects()
        syncToolbar() // ended → no longer playing → drop the blue
    }
    func nativeVideoSeekCompleted(_ sessionId: UInt64, generation: UInt64, finished: Bool) {
        core.native_video_seek_completed(sessionId, generation, finished)
        refreshChapters()
        kick()
        drainEffects()
    }

    /// A drive has gone, or it's there. Apple's player doesn't notice the first: it goes on with its last picture.
    func aDrive(_ at: String, there: Bool) {
        if there { core.a_drive_has_come(at) } else { core.a_drive_has_gone(at) }
        kick()
        drainEffects()
        syncToolbar()
    }

    func nativeVideoFailed(_ sessionId: UInt64, error: String, recoverable: Bool) {
        // A `recoverable` demux/codec failure retries through the FFmpeg session
        // core-side before any error surfaces (task #84 §8a level 2).
        core.native_video_failed(sessionId, error, recoverable)
        pendingSeekTarget = nil  // a failed seek/session clears the pin (plan §H3)
        kick()
        drainEffects()
        syncToolbar() // failure cleared the session → drop the blue
    }

    /// `CoreEffect::WriteClipboard` (via the marker + accessors): text goes on as a string;
    /// an image goes on as one pasteboard item carrying BOTH the rendered TIFF and — when
    /// the photo is a real on-disk file — its file URL, mirroring the Windows
    /// CF_DIBV5 + CF_HDROP pairing. The host toasts afterwards (winit-shell parity).
    private func writeClipboard() {
        let pb = NSPasteboard.general
        // A core-supplied toast (recognized-image text, task #45: "Copied 214 characters" /
        // "Copied text + 1 QR code") wins over the generic fallback. Read it BEFORE taking
        // the payload — `take_clipboard_text` consumes both. "" = none (e.g. Copy File Path).
        let coreToast = core.clipboard_text_toast().toString()
        let files = core.take_clipboard_files().map { $0.as_str().toString() }
        if !files.isEmpty {
            if FileClipboard.write(files, to: pb) { toast(coreToast) } else { core.copy_failed() }
            return
        }
        let text = core.take_clipboard_text().toString()
        if !text.isEmpty {
            pb.clearContents()
            pb.setString(text, forType: .string)
            // Every text copy now carries its own specific toast (details / text / path /
            // description); this is just a safety net for any that doesn't.
            toast(coreToast.isEmpty ? "Copied to clipboard" : coreToast)
            return
        }
        let w = Int(core.clipboard_image_width())
        let h = Int(core.clipboard_image_height())
        let file = core.clipboard_image_file().toString()
        let icc = core.clipboard_image_profile()
        let profile = icc.len() == 0 ? nil : Data(bytes: UnsafeRawPointer(icc.as_ptr()), count: icc.len())
        let moves = core.clipboard_animation_type().toString()
        let whole = core.take_clipboard_animation()
        let rgba = core.take_clipboard_image()
        guard w > 0, h > 0, rgba.len() == w * h * 4 else { return }
        let data = Data(bytes: UnsafeRawPointer(rgba.as_ptr()), count: rgba.len())
        guard let tiff = ClipboardImage.tiff(width: w, height: h, pixels: data, profile: profile) else {
            core.copy_failed()
            return
        }
        let animation = moves.isEmpty ? nil
            : (moves, Data(bytes: UnsafeRawPointer(whole.as_ptr()), count: whole.len()))
        pb.clearContents()
        if pb.writeObjects([ClipboardImage.item(tiff: tiff, animation: animation, file: file)]) {
            toast(animation == nil ? "Copied image" : "Copied animation")
        } else {
            core.copy_failed()
        }
    }

    /// `CoreEffect::SetWindowMode` — the borderless fullscreen **speed mode** (F), NOT
    /// macOS native Spaces fullscreen. Chromeless-but-key: keep `.titled` (a truly
    /// borderless NSWindow can't become key) and hide the titlebar + traffic lights
    /// instead; menu bar + Dock auto-hide while frontmost. NS3 replaces this with the
    /// bespoke window treatment.
    private func setWindowMode(fullscreen: Bool) {
        guard let window = hostWindow else { return }
        blazeTrace("setWindowMode fullscreen=\(fullscreen) frame=\(window.frame)")
        startupFullscreenPending = false
        // Letting the menu bar and the Dock back is a change of the screen to AppKit, and Blaze's own fit to the
        // screen answered it in the middle of the way out: it animated the window, still as large as the screen, into
        // the screen's visible part, eight steps on the app's own thread, before the window got its own frame
        // (task #346). The frame set here fits already.
        switchingWindowMode = true
        defer { switchingWindowMode = false }
        speedModeFullscreen = fullscreen
        refreshProxyIcon() // no title bar in the speed mode → clear; restore on exit
        if fullscreen {
            savedFrame = window.frame
            savedStyleMask = window.styleMask
            // TRUE borderless: dropping `.titled` is what removes Tahoe's superelliptical
            // corner radius + glass rim, so the photo owns every pixel. A bare borderless
            // NSWindow refuses key status (and SwiftUI's window class doesn't override
            // that — the probe below failed on the first attempt), so first make the
            // window keyable-when-borderless, then probe; if it still refuses, fall back
            // to the chromeless-but-titled look rather than a dead keyboard.
            makeKeyableWhenBorderless(window)
            WindowFrameSwap.set([.borderless, .fullSizeContentView], on: window)
            borderlessOK = window.canBecomeKey
            if !borderlessOK {
                WindowFrameSwap.set(savedStyleMask ?? window.styleMask, on: window)
                log("borderless probe failed — keeping the titled fallback")
            }
            NSApp.presentationOptions = [.autoHideMenuBar, .autoHideDock]
            if let screen = window.screen ?? NSScreen.main {
                fill(window, screen.frame)
            }
            window.makeKeyAndOrderFront(nil)
        } else {
            NSApp.presentationOptions = []
            if let mask = savedStyleMask {
                WindowFrameSwap.set(mask, on: window)
            }
            borderlessOK = false
            // Shrink back to the windowed frame and redraw at the new size inside one
            // CoreAnimation transaction: `display: false` + a synchronous `reportSizeNow`
            // means the fullscreen drawable is never squeezed into the smaller layer for a
            // frame, and — because `reportSizeNow` reads the settled bounds directly rather
            // than waiting for AppKit to re-fire the canvas view's `layout()` — the
            // empty-state Open panel re-centers immediately instead of staying placed for
            // the old (fullscreen) surface until a manual resize or hover.
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            if let frame = savedFrame {
                // Belt-and-braces: re-fit the remembered windowed frame to the window's
                // current screen before restoring, so an F exit can never re-impose a
                // frame larger than the screen it lands on (shrink-only; the common
                // same-screen round trip restores exactly).
                let visible = (window.screen ?? NSScreen.main)?.visibleFrame
                window.setFrame(
                    visible.map { Self.shrunkToFit(frame, in: $0) } ?? frame,
                    display: false
                )
            }
            // Settle the SwiftUI-driven canvas bounds *synchronously* before rendering:
            // on the shrink (+ restoring the titled style mask) the canvas view's bounds
            // don't update in-line with `setFrame`, so without this `reportSizeNow` reads
            // the stale fullscreen size and the layer squeezes that frame into the smaller
            // window — the shrunken-buttons regression.
            window.contentView?.layoutSubtreeIfNeeded()
            canvasView?.reportSizeNow()
            CATransaction.commit()
        }
        // The in-transaction report above read the bounds `layoutSubtreeIfNeeded` settled;
        // when SwiftUI instead defers the canvas layout to a later runloop pass, this
        // reconcile (and the per-tick one in `pump()`) re-reports the drifted size then —
        // a no-op when the synchronous path already got it right.
        DispatchQueue.main.async { [weak self] in
            self?.canvasView?.reconcileSizeIfNeeded()
        }
        assertWindowChrome()
    }

    @ObservationIgnored private var savedFrame: NSRect?
    /// On the way into Blaze's F mode or out of it (see `setWindowMode`).
    @ObservationIgnored private var switchingWindowMode = false
    /// The windowed-mode style mask, captured entering F mode and restored on exit.
    @ObservationIgnored private var savedStyleMask: NSWindow.StyleMask?
    /// F mode achieved true borderless (vs the titled fallback) — assertWindowChrome
    /// keeps the mask that way if SwiftUI re-adds `.titled` mid-mode.
    @ObservationIgnored private var borderlessOK = false

    /// Keeps the title in sight outside the quick full screen (task #463).
    @ObservationIgnored private let titleLock = TitleLock()

    /// Window classes already patched keyable (once per class, app lifetime).
    private static var keyablePatched: Set<String> = []

    /// Let `window` stay key without `.titled`: NSWindow refuses key status while
    /// borderless (and SwiftUI's window class keeps that default), which would mean a
    /// dead keyboard in the F speed mode — the effect winit gets from a static
    /// `canBecomeKeyWindow → YES` override on its own NSWindow subclass.
    ///
    /// ⚠ Patch the window's declared CLASS, never the instance's isa: the first version
    /// used `object_setClass` (a dynamic subclass swap), which corrupts KVO's
    /// bookkeeping on an observed object — SwiftUI KVO-observes its window, and the
    /// very next `setStyleMask` crashed in `NSHostingView`'s observer removal
    /// (the owner-reported F-mode segfault). A `class_replaceMethod` override leaves
    /// the KVO shim chain intact. Titled windows already answer yes, so the override
    /// only changes behavior for the borderless speed mode; the Settings window (same
    /// class, always titled) is unaffected.
    private func makeKeyableWhenBorderless(_ window: NSWindow) {
        // Walk past any KVO shim (NSKVONotifying_*) to the real declared class.
        var cls: AnyClass = object_getClass(window) ?? NSWindow.self
        while NSStringFromClass(cls).hasPrefix("NSKVONotifying_"),
              let sup = class_getSuperclass(cls) {
            cls = sup
        }
        let name = NSStringFromClass(cls)
        guard !Self.keyablePatched.contains(name) else { return }
        Self.keyablePatched.insert(name)
        let yes: @convention(block) (AnyObject?) -> Bool = { _ in true }
        for sel in ["canBecomeKeyWindow", "canBecomeMainWindow"] {
            class_replaceMethod(
                cls, NSSelectorFromString(sel),
                imp_implementationWithBlock(yes), "B@:"
            )
        }
    }

    /// Keep the window chrome matching the mode. A one-shot mutation is NOT enough:
    /// SwiftUI owns the viewer window's titlebar and re-asserts transparency /
    /// button visibility on its own update passes (clobbering the F-mode styling — the
    /// owner-reported "titlebar stays, stoplights visible" bug). So the desired chrome is
    /// cheaply re-asserted after every drain, compare-before-set — the same
    /// defeat-the-framework pattern the winit shell uses for per-tick menu state.
    private func assertWindowChrome() {
        // Never mutate the window while a menu is open — a styleMask (or stoplight)
        // write cancels the tracking session, closing the menu in the user's face.
        // The didEndTracking observer re-runs this the moment the menu closes.
        guard menuTrackingDepth == 0 else { return }
        guard let window = hostWindow else { return }
        let fs = speedModeFullscreen
        // Translucent windowed toolbar (task #59 spike, PB_GLASS_TOOLBAR): extend the content
        // under a transparent toolbar so a zoomed/cropped photo shows under the glass — but
        // keep the title bar, traffic lights, and shadow (unlike the borderless speed mode).
        let glass = glassToolbar && !fs
        let wantFullSize = fs || glass
        let wantTransparent = fs || glass
        if fs, borderlessOK {
            // True borderless mode: keep it that way if SwiftUI re-adds `.titled`.
            if window.styleMask.contains(.titled) {
                log("chrome: styleMask ← [.borderless, .fullSizeContentView] (SwiftUI re-added .titled)")
                // This runs after every drain, and some of those are inside a layout (a resize, a new screen).
                WindowFrameSwap.set([.borderless, .fullSizeContentView], on: window)
            }
        } else if window.styleMask.contains(.fullSizeContentView) != wantFullSize {
            log("chrome: styleMask.fullSizeContentView ← \(wantFullSize)")
            let mask = wantFullSize
                ? window.styleMask.union(.fullSizeContentView) : window.styleMask.subtracting(.fullSizeContentView)
            WindowFrameSwap.set(mask, on: window)
        }
        // No shadow in F mode — its rim highlight reads as a border at the screen edge.
        if window.hasShadow != !fs {
            log("chrome: hasShadow ← \(!fs)")
            window.hasShadow = !fs
        }
        if window.titlebarAppearsTransparent != wantTransparent {
            log("chrome: titlebarAppearsTransparent ← \(wantTransparent)")
            window.titlebarAppearsTransparent = wantTransparent
        }
        // Hidden only where there's a title bar to hide it from. Everywhere else a watch keeps it in sight, so that nobody
        // can hide it for a frame (`TitleLock`, task #463).
        titleLock.mayHide = TitleLock.wantsHidden(quickFullScreen: fs, titled: window.styleMask.contains(.titled))
        titleLock.adopt(window)
        let vis: NSWindow.TitleVisibility = titleLock.mayHide ? .hidden : .visible
        if window.titleVisibility != vis {
            log("chrome: titleVisibility ← \(titleLock.mayHide ? "hidden" : "visible")")
            window.titleVisibility = vis
        }
        titleLock.report()
        let sep: NSTitlebarSeparatorStyle = (fs || glass) ? .none : .automatic
        if window.titlebarSeparatorStyle != sep {
            log("chrome: titlebarSeparatorStyle ← \((fs || glass) ? "none" : "automatic")")
            window.titlebarSeparatorStyle = sep
        }
        for kind in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
            if let button = window.standardWindowButton(kind), button.isHidden != fs {
                log("chrome: stoplight \(kind.rawValue) isHidden ← \(fs)")
                button.isHidden = fs
            }
        }
        WindowCloser.shared.adopt(window) { [weak self] in self?.asksAboutSelection() == true }
        // Re-assert the toolbar if SwiftUI swapped its own in during a scene update — the
        // same defeat-the-framework pattern used above (identity check preserves the user's
        // Hide-Toolbar choice, which keeps *our* object, just hidden). Only after the
        // deferred initial install has landed: a synchronous re-assert before then would
        // re-trigger the realization-time crash the defer exists to avoid.
        if toolbarInstalled {
            toolbarController?.reassertIfClobbered(on: window, speedMode: fs)
        }
        // Tell the renderer how tall the glass bar is, so the photo fits below it (task #59).
        updateContentTopInset()
    }

    /// The transparent-toolbar mode (task #59): windowed mode extends the canvas under a
    /// translucent toolbar so a zoomed/cropped photo shows under the glass (fit mode unchanged),
    /// with a legibility scrim. Driven by the `glass_toolbar` setting (default on) — refreshed
    /// on load + on every settings edit (`refreshGlassToolbar`), so the Settings toggle applies
    /// live.
    private(set) var glassToolbar = true

    func refreshGlassToolbar() {
        glassToolbar = core.settings_form().glass_toolbar
    }

    /// Last inset pushed to the core (physical px), so we only re-send + repaint on a change.
    @ObservationIgnored private var lastContentTopInsetPx: UInt32 = .max

    /// The glass bar's height in **points** (0 when off) — drives the SwiftUI legibility scrim.
    private(set) var glassTopInsetPoints: CGFloat = 0

    /// Whether the top legibility scrim should show: the glass toolbar is on, windowed, and
    /// there's an actual bar to sit under.
    var glassScrimVisible: Bool {
        glassToolbar && !speedModeFullscreen && glassTopInsetPoints > 1
    }

    /// How much of the window's top is behind the camera's housing. In the system's own full screen a window begins below it.
    nonisolated static func notch(fullscreen: Bool, window: CGRect, screen: CGRect?, safe: CGFloat) -> CGFloat {
        guard fullscreen, let screen, window.maxY > screen.maxY - safe else { return 0 }
        return safe - (screen.maxY - window.maxY)
    }

    /// Compute the glass bar's height from `contentLayoutRect` (the area below the titlebar +
    /// toolbar) and hand it to the renderer (px) + the scrim overlay (points). `0` when the
    /// spike is off or in speed mode.
    private func updateContentTopInset() {
        guard let window = hostWindow else { return }
        var pts: CGFloat = 0
        if glassToolbar, !speedModeFullscreen, let content = window.contentView {
            pts = max(0, content.bounds.height - window.contentLayoutRect.height)
        }
        if abs(pts - glassTopInsetPoints) > 0.5 { glassTopInsetPoints = pts }
        let hidden = Self.notch(fullscreen: speedModeFullscreen, window: window.frame, screen: window.screen?.frame, safe: window.screen?.safeAreaInsets.top ?? 0)
        if hidden != notch { notch = hidden }
        let px = UInt32((pts * window.backingScaleFactor).rounded())
        guard px != lastContentTopInsetPx else { return }
        lastContentTopInsetPx = px
        core.set_content_top_inset(px)
        core.render() // repaint at the new inset
    }
}

/// The core calls this from other threads when something has arrived that no key press asked for,
/// such as a picture from the photo library (task #88).
private let wakeFramePump: @convention(c) () -> Void = {
    DispatchQueue.main.async { MainActor.assumeIsolated { CoreModel.awake?.wake() } }
}
