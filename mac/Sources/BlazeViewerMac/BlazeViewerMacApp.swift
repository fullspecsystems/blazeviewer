import SwiftUI

/// Handles file opens before or after SwiftUI creates the viewer. Finder and
/// `open -a` deliver URLs here. The CLI parser owns bare paths passed directly
/// to the executable (see NSTreatUnknownArgumentsAsOpen below).
final class AppDelegate: NSObject, NSApplicationDelegate {
    /// Finder / Dock / "Open with" URLs. May fire before the model installs its handler
    /// (a cold double-click launch), so early arrivals are buffered and replayed.
    @MainActor private static var openHandler: (([URL]) -> Void)?
    @MainActor private static var pendingURLs: [URL] = []

    @MainActor static func installOpenHandler(_ handler: @escaping ([URL]) -> Void) {
        openHandler = handler
        if !pendingURLs.isEmpty {
            handler(pendingURLs)
            pendingURLs.removeAll()
        }
    }

    /// Whether the app has launched. macOS hands over the files it was started with before that, so afterwards it's certain that there are none.
    @MainActor private static var hasLaunched = false
    @MainActor private static var launchHandler: (() -> Void)?

    /// Once, as soon as the app has launched and there's a viewer to hear it, whichever comes last.
    @MainActor static func whenLaunched(_ handler: @escaping () -> Void) {
        launchHandler = handler
        tellThatItLaunched()
    }

    @MainActor private static func tellThatItLaunched() {
        guard hasLaunched, let handler = launchHandler else { return }
        launchHandler = nil
        handler()
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        #if BLAZE_MOVIE_LAB
        NSApp.setActivationPolicy(.accessory)
        #else
        NSApp.setActivationPolicy(.regular)
        #endif
        // A single-window viewer: no window tabs — this also stops AppKit auto-injecting
        // "Show Tab Bar"/"Show All Tabs" atop our View menu (winit-menu parity).
        NSWindow.allowsAutomaticWindowTabbing = false
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        #if !BLAZE_MOVIE_LAB
        NSApp.activate()
        // Start Sparkle's background update scheduler (task #65). No-op unless this bundle
        // carries a feed URL (a real assembled .app, not a bare `swift run`) — see Updater.
        Updater.shared.startIfEnabled()
        #endif
        // After SwiftUI has had its chance to open the viewer.
        DispatchQueue.main.async {
            Self.openViewerIfMissing()
            Self.hasLaunched = true
            Self.tellThatItLaunched()
        }
    }

    /// macOS can save "viewer closed" as this app's window state. A direct launch (the
    /// `blaze` command) then restores exactly that: menus, no window, on every launch.
    /// `open` still works because it also sends a reopen event, so send the same one.
    /// Setting `ApplePersistenceIgnoreState` also works but prints to the terminal, and
    /// `.restorationBehavior(.disabled)` does not help (both tried on macOS 27.2).
    @MainActor private static func openViewerIfMissing() {
        guard !NSApp.windows.contains(where: { $0.canBecomeMain }) else { return }
        let reopen = NSAppleEventDescriptor(
            eventClass: AEEventClass(kCoreEventClass),
            eventID: AEEventID(kAEReopenApplication),
            targetDescriptor: .currentProcess(),
            returnID: AEReturnID(kAutoGenerateReturnID),
            transactionID: AETransactionID(kAnyTransactionID))
        _ = try? reopen.sendEvent(options: [.noReply], timeout: 1)
    }

    /// Blaze Viewer is a single-window app by design (task #48, owner call): once the last
    /// window closes there is nothing left to interact with — ContentView's `.onAppear`
    /// wiring (menu bar, FFI bridge, open handlers) never re-runs, so the alternative is
    /// a dead windowless process where File ▸ Open silently does nothing. Quitting routes
    /// through the exact `NSApp.terminate` path Esc already uses: RAM caches drop with the
    /// process, no flush-to-disk step exists (the no-trace guarantee). ⌘W on Settings or
    /// About while the viewer is open still just closes that window — this only fires for
    /// the *last* one.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    /// Set by the model. `asks`: quitting would lose what's selected, and the window asks about that
    /// now. `prepare` is false while files are still being sorted or exported. Then
    /// `poll` says where that stands: 0 quit now, 1 keep waiting, 2 stay open after all, and
    /// `failures` says what went wrong meanwhile, one to a line. `unsaved`, once `prepare` is true: what to say about
    /// changes that a photo library hasn't answered. It gets a few seconds and no more (task #355).
    @MainActor static var quitHandlers:
        (
            asks: () -> Bool, prepare: () -> Bool, poll: () -> UInt8, failures: () -> String,
            unsaved: () -> String
        )?

    /// The Dock, a closed window and a logout end up here without passing through the core, so
    /// this is where they finish sorted files and confirmed exports.
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        MainActor.assumeIsolated {
            guard let quit = Self.quitHandlers else { return .terminateNow }
            // Not once the window is gone: nobody could see the question. If the answer is to quit,
            // the core starts over.
            let window = NSApp.windows.contains { $0.canBecomeMain && ($0.isVisible || $0.isMiniaturized) }
            if window, quit.asks() { return .terminateCancel }
            if quit.prepare() {
                Self.tellBeforeQuitting(quit.unsaved().split(separator: "\n").map(String.init))
                return .terminateNow
            }
            var failures: [String] = []
            // `.common`, because AppKit runs a modal loop while it waits for the reply.
            let timer = Timer(timeInterval: 0.1, repeats: true) { timer in
                MainActor.assumeIsolated {
                    let answer = quit.poll()
                    guard answer != 1 else { return }
                    let viewer = NSApp.windows.contains { $0.canBecomeMain && $0.isVisible }
                    if answer == 2, viewer {
                        // A file failed, or the person opened another: the window says which.
                        timer.invalidate()
                        NSApp.reply(toApplicationShouldTerminate: false)
                        return
                    }
                    failures += quit.failures().split(separator: "\n").map(String.init)
                    // One failed. The others still have to finish.
                    guard quit.prepare() else { return }
                    timer.invalidate()
                    failures += quit.unsaved().split(separator: "\n").map(String.init)
                    Self.tellBeforeQuitting(failures)
                    NSApp.reply(toApplicationShouldTerminate: true)
                }
            }
            RunLoop.main.add(timer, forMode: .common)
            return .terminateLater
        }
    }

    /// The viewer's window is closed already, or about to be, so there's nowhere else to say it.
    @MainActor private static func tellBeforeQuitting(_ messages: [String]) {
        let messages = messages.filter { !$0.isEmpty }
        guard let first = messages.first else { return }
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = first
        alert.informativeText = messages.dropFirst().joined(separator: "\n")
        alert.runModal()
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        MainActor.assumeIsolated {
            if let handler = Self.openHandler {
                handler(urls)
            } else {
                Self.pendingURLs.append(contentsOf: urls)
            }
        }
    }
}

/// The product's display name for every Swift-side surface — the app menu, window titles,
/// alerts, Settings copy.
///
/// Read from the bundle (`CFBundleName`, set in `packaging/macos/Info-swift-host.plist`)
/// rather than hardcoded, so it can never drift from the bundle's own identity. Mirrors
/// `blaze_app_core::APP_NAME` on the Rust side; the fallback covers a bare `swift run` with
/// no assembled bundle. The rename (task #101) found this hardcoded in eight places,
/// including the macOS app menu — hence the single source.
let appName: String =
    Bundle.main.object(forInfoDictionaryKey: "CFBundleName") as? String ?? "Blaze Viewer"

@main
struct BlazeViewerMacApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model: CoreModel

    init() {
        // Kill AppKit's argv-as-documents behavior (the "great windowless-app hunt",
        // resolved): with it on, a bare path in argv[1] becomes a document-open launch
        // that BOTH re-delivers the path as an odoc Apple Event AND — racily —
        // suppresses the initial viewer window (release builds usually win that
        // race; debug builds reliably lose it: windowless app, live menu bar —
        // measured 2026-07-12). We parse argv ourselves (the shared blaze-cli surface),
        // so the AppKit scan is pure hazard. Finder / Dock / `open` launches arrive
        // as Apple Events, not argv — unaffected. Registered before NSApplication
        // finishes launching, which is when the scan reads it.
        UserDefaults.standard.register(defaults: ["NSTreatUnknownArgumentsAsOpen": "NO"])
        // The CLI preflight (task #78) runs before ANYTHING ELSE: a terminal `--help` /
        // `--version` / usage error prints and exits here — no window, no Sparkle, no
        // decode-pool engine. `model` is deliberately constructed in this init (not a
        // property initializer, which would run first) so a non-proceed launch never
        // builds it. On proceed, CoreModel.init feeds the same argv through
        // `apply_launch_args` for the session overrides.
        Launch.act(on: Launch.preflight())
        // `--pb-door-shot <dir>`: render the door card to PNGs and exit — before the
        // window, deliberately. It shot from `onAppear` at first, and hung forever on a
        // Mac whose console was at the login window: no session, no scene, no `onAppear`.
        // The whole point of the harness is to see the card where the screen can't be
        // captured, so it must not need a screen to run.
        DoorShot.runIfRequested(artwork: CoreModel.loadDoorArtwork(), padlock: CoreModel.loadPadlockArtwork())
        _model = State(initialValue: CoreModel())
    }

    var body: some Scene {
        // A single viewer for the lifetime of the app. File opens go to the
        // delegate, including a document event that arrives before the canvas.
        Window(appName, id: "viewer") {
            ContentView(model: model)
        }
        // Only for the very first window, as on Windows and Linux: with SwiftUI's own 900 by 450, Browse took more than half of it. After that
        // it's as somebody left it.
        .defaultSize(width: 1280, height: 800)
        // ⌘, / App menu ▸ Settings… — reached via ShowDialog("settings") →
        // `openSettingsAction` (installed by ContentView; only a view can grab the
        // environment's openSettings action).
        Settings {
            SettingsView(model: model)
        }
        // The window exactly fits SettingsView's fixed frame — not resizable (a
        // deliberate punt after five failed attempts at vertical-only resizing; see
        // the note on SettingsView's frame).
        .windowResizability(.contentSize)
    }
}

/// The viewer window: the wgpu canvas fills it edge to edge (the NS1 effect-log debug
/// chrome retired with the NS2 dialogs — the FFI trace still prints on a terminal launch),
/// with the NS2 dialog sheets presented over it.
struct ContentView: View {
    let model: CoreModel
    @Environment(\.openSettings) private var openSettings

    // Measured geometry (in the "content" coordinate space) that drives the shared-margin
    // layout: the info line's pill frame, the two corner panels' frames, and the canvas size.
    // The info line is measured independently of the panels, so using it to size/position them
    // (and the toast) is a one-way dependency — no layout feedback loop.
    @State private var contentSize: CGSize = .zero
    @State private var infoLineFrame: CGRect = .zero
    @State private var treeFrame: CGRect = .zero
    @State private var inspectorFrame: CGRect = .zero

    /// The one shared spacing the whole chrome lays out on — panel↔edge, info-line↔edge,
    /// toast↔info-line, etc. On macOS 26+ `WindowCornerInsetReader` drives it from the OS
    /// window corner radius (so it tracks the corners and never drifts); seeded with — and, on
    /// older systems, held at — `Layout.edge`.
    @State private var edge: CGFloat = Layout.edge

    private static let contentSpace = "content"

    /// A corner panel only reserves room above the info line if it *actually* overlaps it
    /// horizontally (a wide tree + a right-aligned line don't; a narrow one leaves the line
    /// alone). Vertical overlap is a given — the panel is exactly what we're capping. A small
    /// tolerance keeps a hairline touch from shrinking a panel (margin of error is fine here).
    private func overlapsInfoLine(_ panel: CGRect) -> Bool {
        guard model.infoLineVisible, !infoLineFrame.isEmpty, !panel.isEmpty else { return false }
        // Fire the cap a little BEFORE the panel actually touches the info line — the measured
        // frames don't fully account for the panel's border/shadow, so a small safety margin
        // guarantees they never visibly overlap (cheaper than under-shrinking and touching).
        let safety: CGFloat = 8
        return panel.maxX > infoLineFrame.minX - safety && panel.minX < infoLineFrame.maxX + safety
    }

    /// A corner panel's max height: the full window height minus the top+bottom edge insets,
    /// but capped to stop `edge` above the info line when it would otherwise collide with it.
    private func panelMaxHeight(_ panel: CGRect) -> CGFloat {
        let full = max(120, contentSize.height - 2 * edge)
        guard overlapsInfoLine(panel) else { return full }
        return max(120, min(full, infoLineFrame.minY - 2 * edge))
    }

    /// The area the door card lays itself out in: the whole window minus the edge insets.
    ///
    /// Deliberately **not** the space between open side panels. Centring in that gap makes
    /// the card drift toward whichever panel is narrower (owner, 2026-07-17: with a wide
    /// Details panel it "just mostly looks off"), a space-between feel where the eye expects
    /// dead-centre. So the card is always centred in the window, and if a wide panel on a
    /// narrow window ever overlaps it, the panel simply draws on top (the card sits below
    /// every panel in the stack) — a rare, graceful collision the owner prefers to a
    /// permanently off-centre card.
    private var doorCardArea: CGSize {
        CGSize(
            width: max(0, contentSize.width - 2 * edge),
            height: max(0, contentSize.height - 2 * edge))
    }

    /// The check clears the panel in the top right corner, unless the window is too narrow.
    private var selectedSignInset: CGFloat {
        guard model.inspectorVisible || model.exportVisible, !inspectorFrame.isEmpty else {
            return edge
        }
        let beside = contentSize.width - inspectorFrame.minX + edge / 2
        return beside + 48 < contentSize.width ? beside : edge
    }

    /// The toast sits `edge` above the info line (or `edge` off the bottom when it's hidden),
    /// so the toast→line and line→bottom gaps match.
    private var toastBottomInset: CGFloat {
        guard model.infoLineVisible || model.datePassingVisible, !infoLineFrame.isEmpty else {
            return aboveWaveform(edge)
        }
        return aboveWaveform((contentSize.height - infoLineFrame.minY) + edge)
    }

    /// `inset`, or as far up as it takes when the waveform and the title under it are there.
    private func aboveWaveform(_ inset: CGFloat) -> CGFloat {
        /// A toast with two lines is higher, and that much of an overlap does no harm.
        let toast: CGFloat = 40
        guard let wave = model.waveform else { return inset }
        let bottom = wave.title == nil ? wave.bottom : wave.titleBottom
        let top = wave.bottom + wave.size.height
        return inset + toast > bottom && inset < top ? top + 10 : inset
    }

    /// Something that comes and goes over the picture. Its animation stays in here: on the window's own
    /// chain it covers the canvas as well, and when that got its size at launch it grew from the top
    /// left, one redraw after another.
    private func passing<Shown: Equatable, Content: View>(
        _ animation: Animation, _ shown: Shown, @ViewBuilder _ content: () -> Content
    ) -> some View {
        ZStack { content() }
            .animation(animation, value: shown)
            .animation(.easeInOut(duration: 0.2), value: toastBottomInset)
    }

    /// The keys at the bottom of the empty window. Whatever else appears there takes their place.
    private var navigationTipsVisible: Bool {
        model.openPanelVisible && !model.helpVisible && !model.toastVisible
            && !model.exportNoticeVisible && !model.fullscreenHintVisible
    }

    /// What the photo needs beside Browse, so that its panels still fit.
    private static let leastPhoto: CGFloat = 360
    @State private var windowWidth: CGFloat = 0

    var body: some View {
        window
            // SwiftUI owns the viewer titlebar surface and repaints it over the
            // AppKit-side transparency during its own update passes — hide it through
            // SwiftUI itself while the F speed mode is on (the AppKit props are also
            // re-asserted each drain; both are needed to keep the bar gone on Tahoe).
            .toolbarBackground(
                model.speedModeFullscreen ? Visibility.hidden : .automatic,
                for: .windowToolbar
            )
            // Drive the titlebar filename + "N of M" subtitle through SwiftUI — it owns the
            // viewer titlebar and would otherwise clobber a direct AppKit `window.subtitle`
            // write (the subtitle vanished; see `CoreModel.applyWindowTitle`).
            //
            // On all of the window, not on the photo: beside Browse that's one of two, and the title went away for a moment
            // when folders were opened there (the owner, 2026-12-29).
            .navigationTitle(model.windowTitleText)
            .navigationSubtitle(model.windowSubtitleText)
    }

    @ViewBuilder private var window: some View {
        if BrowseModel.isOn {
            // Side by side, so Browse never covers anything. Everything over the photo goes by the photo's own room.
            // `isShown` and not `state`: that's another one with every row that comes, and all of the photo's half would be
            // made anew each time.
            HStack(spacing: 0) {
                if model.browse.isShown {
                    BrowsePane(
                        model: model, browse: model.browse,
                        room: max(BrowsePane.leastList, windowWidth - Self.leastPhoto),
                        gap: model.browse.toolbarGap.map { (windowWidth - $0).rounded() }
                    )
                    .layoutPriority(1)
                }
                photo(leastWidth: model.browse.isShown ? Self.leastPhoto : 520)
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: {
                windowWidth = $0
                // Once the toolbar has been laid out for it, too.
                DispatchQueue.main.async { model.findToolbarGap() }
            }
        } else {
            photo(leastWidth: 520)
        }
    }

    private func photo(leastWidth: CGFloat) -> some View {
        MetalCanvas(model: model)
            // The borderless speed mode (F) keeps `.titled` (a borderless NSWindow can't
            // become key) and instead extends content under a transparent titlebar
            // (`.fullSizeContentView`). SwiftUI still insets for that titlebar's safe
            // area, which left a titlebar-height strip visible — ignoring it lets the
            // canvas truly fill the screen. A no-op in windowed mode (the content rect
            // excludes the titlebar there, so there's no inset to ignore).
            //
            // Subtitles (task #90) ride the canvas itself, not the chrome chain: the core
            // places them in the CANVAS's space (full window, physical px ÷ scale), and this
            // is the only place that shares it. Attached here — inside the canvas's own
            // safe-area escape, before any chrome overlay — the two agree exactly.
            //
            // Measured, because it isn't obvious: attached further down the chain the
            // overlay starts at y=32 and is 1734pt tall against the canvas's 1786, so every
            // subtitle rides ~52pt low. That's invisible until a zoomed (or Crop-to-Fill)
            // video clamps the block flush to the bottom — and then the last line is cut off
            // by exactly the inset. Putting it here fixes the cause instead of the symptom,
            // and leaves the panels / scrim / info line untouched.
            .overlay(alignment: .topLeading) {
                if let img = model.subtitleImage {
                    Image(decorative: img, scale: 1)
                        .resizable()
                        .interpolation(.high)
                        .frame(width: model.subtitleRect.width, height: model.subtitleRect.height)
                        .offset(x: model.subtitleRect.minX, y: model.subtitleRect.minY)
                        .allowsHitTesting(false)
                }
            }
            .ignoresSafeArea()
            .frame(minWidth: leastWidth, minHeight: 360)
            // Track the OS window-corner radius for the shared edge gap (macOS 26+). Full-bleed
            // behind the canvas, so its corner-adaptive insets are the window's; older systems
            // keep `edge`.
            .background {
                if #available(macOS 26.0, *) {
                    WindowCornerInsetReader { edge = $0 }
                }
            }
            // The canvas fills the window, so its size is the layout's content size — the
            // basis for every overlay's shared-margin math.
            .onGeometryChange(for: CGSize.self) { $0.size } action: { contentSize = $0 }
            // The translucent-toolbar legibility scrim (task #59) — the lowest overlay, so the
            // panels / title / toast all draw over it rather than being tinted by it. Only
            // present in the glass-toolbar mode; sized to the bar.
            .overlay(alignment: .top) {
                if model.glassScrimVisible {
                    GlassTopScrim(height: model.glassTopInsetPoints)
                }
            }
            // The empty-state welcome surface (task #54): shown when no photos are
            // loaded; hidden while Help is up (Help takes the center). A native view, so
            // its buttons own their hover/click — no HUD hit-rect leaks under a panel.
            .overlay(alignment: .center) {
                if !model.emptyAlbum.isEmpty && !model.helpVisible {
                    EmptyAlbumView(text: model.emptyAlbum)
                } else if model.openPanelVisible && !model.helpVisible {
                    EmptyStateView(model: model)
                        .transition(.opacity)
                }
            }
            .overlay(alignment: .bottom) {
                passing(.easeInOut(duration: 0.2), navigationTipsVisible) {
                    if navigationTipsVisible {
                        NavigationTipsView(model: model)
                            .padding(.bottom, toastBottomInset)
                            .transition(.opacity)
                            .allowsHitTesting(false)
                    }
                }
            }
            // The archive door card (task #105) is **content chrome**: it stands in for the
            // photo that isn't there (a door's frame is a 1×1 transparent sentinel), so it
            // draws here — above the empty canvas, below every real panel, which then
            // overlaps it exactly as it would overlap a photo. Centred in the *unobstructed*
            // area: an open side pane shifts it rather than sitting on top of it.
            //
            // No fade timer and no hover-to-hold, unlike the play hint it replaced for
            // archives: the card is the item's content, not a nag about it, so it stays for
            // as long as the door is on screen — including while blazing, where hiding it
            // would leave an entirely blank screen.
            .overlay {
                if model.doorVisible {
                    DoorCardView(model: model, available: doorCardArea)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .center)
                        // Nor does it fade when something else comes with an animation at the same moment.
                        .transition(.identity)
                }
            }
            // So is a text file's text (task #173), and it covers the whole window.
            .overlay {
                if model.textVisible {
                    TextFile(model: model)
                        .ignoresSafeArea()
                        .transition(.identity)
                    if model.textPageNumber != 0 {
                        MarkdownPage(model: model, number: model.textPageNumber)
                            .ignoresSafeArea()
                            .transition(.identity)
                    }
                }
            }
            .overlay(alignment: .bottom) {
                if let ways = model.bookWays {
                    BookBar(ways: ways, page: model.videoLetterboxCGColor, model: model)
                        .frame(maxWidth: 520)
                        .frame(height: BookWays.height)
                        .padding(.horizontal, 28)
                        .padding(.bottom, 12)
                        .ignoresSafeArea()
                        .transition(.identity)
                }
            }
            .overlay(alignment: .top) {
                SourceSwitchLayer(model: model, edge: edge, aside: model.textFinder.shown && contentSize.width < SourceSwitchLayer.besideFind(model.fileSides))
                    .ignoresSafeArea()
            }
            .overlay(alignment: .topTrailing) {
                if model.textVisible, model.textFinder.shown {
                    TextFinderView(finder: model.textFinder) { model.closeTextFinder() }
                        .padding(.top, model.controlsTop + edge)
                        // Left of Details, if that's there.
                        .padding(.trailing, selectedSignInset)
                        .ignoresSafeArea()
                }
            }
            // A song's waveform and card are its content, so every panel goes over them.
            .overlay(alignment: .bottom) {
                if let waveform = model.waveform {
                    WaveformView(waveform: waveform, model: model, panelOpacity: model.panelOpacity)
                        .allowsHitTesting(false)
                }
            }
            .overlay(alignment: .bottom) {
                if let waveform = model.waveform, let tools = model.waveformTools {
                    WaveformToolsView(waveform: waveform, tools: tools, model: model)
                }
            }
            .overlay(alignment: .bottom) {
                if let words = model.songWords {
                    SongWordsView(words: words).allowsHitTesting(false)
                }
            }
            .overlay(alignment: .bottom) {
                if let notes = model.moduleNotes, let card = model.songCard {
                    ModuleNotesView(notes: notes, model: model, card: card, opacity: model.panelOpacity)
                        .allowsHitTesting(false)
                } else if let card = model.songCard {
                    SongCardView(card: card, opacity: model.panelOpacity)
                        .allowsHitTesting(false)
                }
            }
            // The decode-failure placeholder (task #127) — content chrome for a file that
            // can't be shown, drawn like the door card (above the empty canvas, below every
            // real panel). Hidden while Help owns the center, so the two never overlap.
            .overlay {
                if model.decodeFailed && !model.helpVisible {
                    DecodeErrorView(
                        name: model.decodeErrorName,
                        reason: model.decodeError,
                        isInfo: model.decodeIsInfo,
                        title: model.decodeTitle,
                        artwork: model.decodeIsInfo ? nil : model.fireArtwork(),
                        page: model.pdfLocked ? model.pdfPageArtwork() : nil,
                        padlock: model.pdfLocked ? model.padlockArtwork() : nil,
                        opacity: model.panelOpacity,
                        unlock: model.pdfLocked ? { model.triggerPlay() } : nil,
                        openLibrary: model.photoLibraryHere ? { model.toolbarAction("open_library") } : nil
                    )
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .center)
                    .transition(.opacity)
                }
            }
            // What's selected (tasks #259 and #283), beside the panel when there's one in that corner.
            // One small sign does both (the owner, 2026-12-24): the count's own check takes the accent
            // colour on a selected photo. Where the count isn't there, that one stands alone.
            .overlay(alignment: .topTrailing) {
                ZStack(alignment: .trailing) {
                    if model.selectionCountShown {
                        SelectionCount(model: model, here: model.selectedHere)
                            .transition(.opacity)
                    } else if model.selectedHere {
                        SelectedSign()
                            .transition(.scale(scale: 0.6).combined(with: .opacity))
                    }
                }
                .frame(height: SelectionCount.height)
                .padding(.top, edge)
                .padding(.trailing, selectedSignInset)
            }
            // A file that Blaze can't show, whose row is selected (task #452). It covers all that's in the viewer, a song's card and a book's
            // line included, and the panels lie over it. It comes and goes at once, as the photo would.
            .overlay {
                if let card = model.otherCard {
                    ZStack {
                        Color(cgColor: model.videoLetterboxCGColor).ignoresSafeArea().accessibilityHidden(true)
                        OtherCardView(
                            card: card, picture: model.otherCardPicture, opacity: model.panelOpacity, available: doorCardArea,
                            onOpen: { model.openOtherCard() }
                        )
                        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { model.otherCardFrame = $0 }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .transition(.identity)
                }
            }
            // Native rich panels (task #54, mac-first) layer over the canvas here. The
            // core suppresses their HUD rasterization, so there's no double-draw; the
            // panel receives its own pointer/scroll (SwiftUI hit-tests it above the
            // canvas) while the rest falls through to pan/zoom/nav.
            //
            // The Inspector rides the top-trailing corner (parallel to the folder tree,
            // and top-anchored so switching tabs doesn't shift it). Help is mutually
            // exclusive with it in the core, so they never co-show. GeometryReader hands
            // it the available height for fit-to-content-then-scroll.
            .overlay {
                if model.inspectorVisible {
                    InspectorPanelView(
                        model: model,
                        maxHeight: panelMaxHeight(inspectorFrame),
                        maxWidth: max(280, contentSize.width - 80)
                    )
                    .onGeometryChange(for: CGRect.self) {
                        $0.frame(in: .named(Self.contentSpace))
                    } action: { inspectorFrame = $0 }
                    .frame(
                        maxWidth: .infinity, maxHeight: .infinity,
                        alignment: .topTrailing
                    )
                    .padding(.trailing, edge)
                    .padding(.top, edge)
                    .transition(.opacity)
                } else if model.exportVisible {
                    // Export mode (task #89) takes the Inspector's slot — the core shows one
                    // or the other, never both.
                    ExportPanelView(model: model, maxHeight: panelMaxHeight(inspectorFrame))
                        .onGeometryChange(for: CGRect.self) {
                            $0.frame(in: .named(Self.contentSpace))
                        } action: { inspectorFrame = $0 }
                        .frame(
                            maxWidth: .infinity, maxHeight: .infinity,
                            alignment: .topTrailing
                        )
                        .padding(.trailing, edge)
                        .padding(.top, edge)
                        .transition(.opacity)
                }
            }
            // The folder tree rides the leading edge (where the HUD tree sat), top-aligned.
            // The Thumbnails strip (task #83) is the same pane's second tab, so it mounts
            // in the same slot — the core guarantees at most one of the two is visible.
            .overlay {
                if model.treeVisible {
                    FolderTreePanelView(
                        model: model,
                        maxHeight: panelMaxHeight(treeFrame),
                        maxWidth: max(280, contentSize.width - 80)
                    )
                    .onGeometryChange(for: CGRect.self) {
                        $0.frame(in: .named(Self.contentSpace))
                    } action: { treeFrame = $0 }
                    .frame(
                        maxWidth: .infinity, maxHeight: .infinity,
                        alignment: .topLeading
                    )
                    .padding(.leading, edge)
                    .padding(.top, edge)
                    .transition(.opacity)
                } else if let contents = model.bookContents {
                    BookContentsPanelView(
                        model: model, contents: contents, maxHeight: panelMaxHeight(treeFrame), maxWidth: max(280, contentSize.width - 80)
                    )
                    .onGeometryChange(for: CGRect.self) {
                        $0.frame(in: .named(Self.contentSpace))
                    } action: { treeFrame = $0 }
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    .padding(.leading, edge)
                    .padding(.top, edge)
                    .transition(.opacity)
                } else if model.thumbsVisible {
                    ThumbnailsPanelView(
                        model: model,
                        maxHeight: panelMaxHeight(treeFrame),
                        maxWidth: max(280, contentSize.width - 80)
                    )
                    .onGeometryChange(for: CGRect.self) {
                        $0.frame(in: .named(Self.contentSpace))
                    } action: { treeFrame = $0 }
                    .frame(
                        maxWidth: .infinity, maxHeight: .infinity,
                        alignment: .topLeading
                    )
                    .padding(.leading, edge)
                    .padding(.top, edge)
                    .transition(.opacity)
                }
            }
            // The ambient scan pill (④) rides the top-center, above the canvas and the
            // corner panels but below Help — non-blocking, so you browse the streamed-in
            // photos while it walks. Shown only past the reveal delay (no flash on a fast
            // folder). Ignores the safe area so it clears the transparent titlebar strip.
            .overlay(alignment: .top) {
                passing(.easeInOut(duration: 0.2), model.scanPillVisible) {
                    if let notice = model.discNotice, !model.helpVisible {
                        HStack(spacing: 12) {
                            Image(systemName: "opticaldisc")
                            Text(notice.reason).font(.callout).fixedSize(horizontal: false, vertical: true)
                            Button("Browse Clips") { model.answerDiscNotice(notice.id, browse: true) }
                                .buttonStyle(.borderedProminent)
                            Button { model.answerDiscNotice(notice.id, browse: false) } label: {
                                Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Dismiss")
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 10)
                        .panelBackground(opacity: model.panelOpacity)
                        .arrowCursorOnHover()
                        .padding(edge)
                    } else if model.scanPillVisible {
                        ScanPillView(model: model)
                            .padding(.top, edge)
                            .transition(.move(edge: .top).combined(with: .opacity))
                    }
                }
            }
            // The native one-line info readout (`i`), in the bottom corner the Settings
            // alignment picks (right by default). Non-interactive; the toast rides above it.
            .overlay(alignment: infoLineAlignment(model.infoLineAlign)) {
                // It's about the photo, and so is the playback row in it.
                if model.infoLineVisible, model.otherCard == nil {
                    // Capture the layout at the transition boundary. SwiftUI retains the
                    // outgoing view while its opacity falls, even after controls turn off.
                    let playbackRow = model.videoControlsVisible
                    InfoLineView(model: model, playbackRow: playbackRow)
                        .onGeometryChange(for: CGRect.self) {
                            $0.frame(in: .named(Self.contentSpace))
                        } action: { frame in
                            infoLineFrame = frame
                            if playbackRow { model.measureMovieBar(frame, edge: edge) }
                        }
                        .padding(.horizontal, edge)
                        .padding(.bottom, edge)
                        // Interactive only when the video playback row is present (its
                        // play/pause + scrubber need clicks/drags); otherwise the corner pill
                        // stays click-through so it never swallows canvas input (task 79.9).
                        .allowsHitTesting(playbackRow)
                        // Explicit (was the implicit default) so it reads the same as the
                        // corner panels; the fade is driven by `withAnimation` in the model.
                        .transition(.opacity)
                }
            }
            // The date going by while someone moves fast, in the info line's place.
            .overlay(alignment: infoLineAlignment(model.infoLineAlign)) {
                if model.datePassingVisible {
                    DatePassingView(model: model)
                        .onGeometryChange(for: CGRect.self) {
                            $0.frame(in: .named(Self.contentSpace))
                        } action: { infoLineFrame = $0 }
                        .padding(.horizontal, edge)
                        .padding(.bottom, edge)
                        .allowsHitTesting(false)
                        .transition(.opacity)
                }
            }
            // The play hint rides the same bottom-center spot as the toast, just above the info
            // line. Unlike the toast it IS interactive (hover holds it, click plays), so it
            // keeps hit-testing. They rarely co-occur; the toast layers above it when they do.
            .overlay(alignment: .bottom) {
                passing(.easeInOut(duration: 0.22), model.playHintVisible) {
                    if model.playHintVisible, model.otherCard == nil {
                        PlayHintView(model: model)
                            .padding(.bottom, toastBottomInset)
                            .transition(.opacity)
                    }
                }
            }
            // The export notice (task #89): the clickable "Exported name.png" pill — same
            // bottom-center spot; interactive (hover holds it, click shows it in Finder).
            .overlay(alignment: .bottom) {
                passing(.easeOut(duration: 0.22), model.exportNoticeVisible) {
                    if model.exportNoticeVisible {
                        ExportNoticeView(model: model)
                            .id(model.exportNoticeSeq)
                            .padding(.bottom, toastBottomInset)
                            .transition(.move(edge: .bottom).combined(with: .opacity))
                    }
                }
            }
            // The unified native toast rides the bottom-center, above where the info line
            // sits, and topmost so transient feedback (copy, rotate, "Scan stopped", …) is
            // never occluded by a panel. Non-interactive; it fades itself out.
            .overlay(alignment: .bottom) {
                passing(.easeOut(duration: 0.22), model.toastVisible) {
                    if model.toastVisible {
                        ToastView(model: model)
                            .padding(.bottom, toastBottomInset)
                            .transition(.move(edge: .bottom).combined(with: .opacity))
                            .allowsHitTesting(false)
                    }
                }
            }
            // The "Press F to exit fullscreen" hint — bottom-center (like the toast), shown
            // when speed mode is entered by mouse. Non-interactive; the model fades it after 6s.
            .overlay(alignment: .bottom) {
                passing(.easeInOut(duration: 0.3), model.fullscreenHintVisible) {
                    if model.fullscreenHintVisible {
                        FullscreenHintView(model: model)
                            .padding(.bottom, toastBottomInset)
                            .transition(.opacity)
                            .allowsHitTesting(false)
                    }
                }
            }
            // Help last = topmost: it's an ephemeral reference sheet centered over the
            // photo, so it should occlude the tree/inspector (which it overlaps) rather
            // than slide under them.
            .overlay {
                if model.helpVisible {
                    HelpPanelView(
                        sections: model.helpSections,
                        contextGuide: model.contextGuide,
                        onClose: { model.closeHelp() },
                        maxHeight: max(120, contentSize.height - 2 * edge)
                    )
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .center)
                    .transition(.opacity)
                }
            }
            // Frames above are measured in this space so the shared-margin math (panel caps,
            // toast offset) is all in one consistent coordinate system.
            .coordinateSpace(.named(Self.contentSpace))
            .onAppear {
                // After SwiftUI has installed its own main menu, replace it with ours.
                model.installMenuBarIfNeeded()
                // A forced Light/Dark Theme preference (#46) overrides the app's
                // appearance from the first frame; System leaves the OS in charge.
                model.applyAppearancePreference()
                model.refreshPanelOpacity()  // the saved "Panel opacity" for the chrome
                model.refreshGlassToolbar()  // the saved "Transparent toolbar" default (#59)
                model.openLaunchPathIfAny()
                AppDelegate.whenLaunched { model.startedWithNothing() }
                #if BLAZE_MOVIE_LAB
                Task { await model.runMovieLab() }
                #endif
                #if BLAZE_AV_SYNC_QA
                Task { await model.exerciseSessionAudio() }
                #endif
                model.openSettingsAction = { openSettings() }
                model.runFSmokeIfRequested()
            }
            // Password / Loading / Scanning ride one item-driven sheet. The binding's
            // nil-write is the *user* dismissal signal (Esc/etc. beyond the buttons);
            // a programmatic CloseDialog clears activeSheet directly and never lands here.
            .sheet(
                item: Binding(
                    get: { model.activeSheet },
                    set: { if $0 == nil { model.userDismissedSheet() } }
                )
            ) { kind in
                switch kind {
                case .password: PasswordSheetView(model: model)
                case .ask: AskSheetView(model: model)
                case .page: PageSheetView(model: model)
                case .date: DateSheetView(model: model)
                case .album: AlbumSheetView(model: model)
                case .albumName: AlbumNameSheetView(model: model)
                case .loading: LoadingSheetView(model: model)
                case .scanning: ScanningSheetView(model: model)
                case .fileName: FileNameSheetView(model: model)
                case .server: ConnectToServerView(connector: model.server)
                }
            }
    }
}

/// Bottom-corner placement for the native info line, from the Settings alignment
/// (0 = left, 1 = center, 2 = right — the default).
private func infoLineAlignment(_ align: Int) -> Alignment {
    switch align {
    case 0: return .bottomLeading
    case 1: return .bottom
    default: return .bottomTrailing
    }
}
