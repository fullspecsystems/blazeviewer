import AppKit
import BlazeMacFfi
import SwiftUI
import UniformTypeIdentifiers

enum SettingsTab { case general, appearance, text, video, ai, quickSort, shortcuts }

/// The Settings window auto-saves form changes after a short debounce.
/// Shortcuts commit immediately. Closing the window flushes pending edits.
struct SettingsView: View {
    @Bindable var model: CoreModel

    /// Shared form draft for General, Appearance, Video and AI (Swift value types for clean SwiftUI bindings).
    @State private var draft = SettingsDraft()
    @State private var loaded = false
    /// The current image's containing folder at open ("" = nothing open) — shown,
    /// grayed, as the unpinned "Open files in" default.
    @State private var currentImageFolder = ""
    /// The pending debounced apply (trailing-edge, 250 ms) — see `scheduleApply`.
    @State private var applyTask: Task<Void, Never>?
    /// AI tab: the Test-connection probe state (runs off the main thread).
    @State private var connTesting = false
    @State private var connResult: ConnResult?
    /// Models the last probe listed (vision-capable first) — fills the Model picker.
    @State private var describeModels: [String] = []
    /// Whether the reactivate-and-retry (see `autoListModelsIfNeeded`) has already fired
    /// once this Settings-window session — a single follow-up attempt, not a poll.
    @State private var retriedModelsOnActivate = false
    /// File-associations section: how many of `defaultTargetTypes` currently open in
    /// Blaze Viewer (drives the status line), whether a Set is in flight, and whether the
    /// app is running App-Translocated — a read-only Gatekeeper copy where setting a
    /// default is a silent no-op, so we steer the user to move it to Applications first.
    @State private var defaultTypeCount = 0
    @State private var settingDefault = false
    @State private var isAppTranslocated = false
    /// Sparkle auto-update prefs (task #65) — mirrors of `Updater.shared`, loaded on open.
    /// These are Mac-only and persisted by Sparkle (its own UserDefaults), so they live
    /// OUTSIDE `draft`/`settings.toml` and write straight through on toggle — no debounce.
    @State private var autoUpdateCheck = true
    @State private var autoUpdateInstall = true

    /// A finished Test-connection probe: `ok` colors the summary line.
    private struct ConnResult { let ok: Bool; let message: String }

    /// The tallest a Settings tab may be: the screen's visible height less room for the window's
    /// titlebar + tab bar + a margin, so a big tab (Shortcuts) never runs off-screen — its Form
    /// scrolls the overflow instead.
    private var settingsHeightCap: CGFloat {
        max(400, (NSScreen.main?.visibleFrame.height ?? 900) - 120)
    }

    var body: some View {
        // One fixed size for every tab (`settingsTab`, task #58) — grouped Forms resist
        // auto-measuring, so this is the pragmatic call over per-tab hand-tuning. The window
        // stays put when switching tabs.
        TabView(selection: $model.settingsTab) {
            generalPane
                .settingsTab(cap: settingsHeightCap)
                .tabItem { tabLabel("General", symbol: "slider.horizontal.3") }
                .tag(SettingsTab.general)
            appearancePane
                .settingsTab(cap: settingsHeightCap)
                .tabItem { tabLabel("Appearance", symbol: "paintbrush") }
                .tag(SettingsTab.appearance)
            if text_enabled() {
                TextPane(text: model.text)
                    .settingsTab(cap: settingsHeightCap)
                    .tabItem { tabLabel("Text", symbol: "doc.plaintext") }
                    .tag(SettingsTab.text)
            }
            VideoPane(
                model: model, deinterlace: $draft.deinterlace,
                movieNightMode: $draft.movieNightMode,
                soundPicture: $draft.soundPicture, continuousEpisodes: $draft.continuousEpisodes)
                .settingsTab(cap: settingsHeightCap)
                .tabItem { tabLabel("Playback", symbol: "film") }
                .tag(SettingsTab.video)
            aiPane
                .settingsTab(cap: settingsHeightCap)
                .tabItem { tabLabel("AI", symbol: "sparkles") }
                .tag(SettingsTab.ai)
            // Its own pane + its own pull/push (task #136): sixteen folder rows is a
            // screen's worth of content, and folding it into General would both blow that
            // tab's height and bury a feature you configure once and then use for hours.
            QuickSortTabs(model: model)
                .settingsTab(cap: settingsHeightCap)
                .tabItem { tabLabel("Quick Sort", symbol: "tray.full") }
                .tag(SettingsTab.quickSort)
            ShortcutsPane(model: model)
                .settingsTab(cap: settingsHeightCap)
                .tabItem { tabLabel("Shortcuts", symbol: "keyboard") }
                .tag(SettingsTab.shortcuts)
        }
        .onAppear {
            if !loaded {
                draft = SettingsDraft(form: model.settingsForm())
                currentImageFolder = model.currentImageFolder()
                model.keymapBeginEdit()
                refreshDefaultViewerState()
                autoUpdateCheck = Updater.shared.automaticallyChecksForUpdates
                autoUpdateInstall = Updater.shared.automaticallyDownloadsUpdates
                loaded = true
            }
        }
        // Auto-save: every draft change lands Rust-side after a quiet moment. The
        // onAppear load also trips this once; the core drops an unchanged form on the
        // floor, so that echo never touches disk.
        .onChange(of: draft) {
            scheduleApply()
        }
        // "Remember my choice" in the viewer sets one of these while this window is open, which
        // would otherwise put back what it had when it closes.
        .onChange(of: model.escAnswersRemembered) {
            draft.escFullscreen = SettingsDraft(form: model.settingsForm()).escFullscreen
        }
        .onChange(of: model.copyAnswersRemembered) {
            draft.copyPhoto = SettingsDraft(form: model.settingsForm()).copyPhoto
        }
        // Esc closes the window, like every other dialog here (DialogViews' Cancel
        // buttons) and Esc on Windows; edits are already applied, so it's just a close.
        // A cancel-action button rather than `.onExitCommand`: that one only fires while
        // a control inside has keyboard focus, which with keyboard navigation off is
        // only a text field, so Esc did nothing on most of the window. Invisible, because
        // an auto-saving Settings window has no Cancel to show. The Shortcuts tab's key
        // capture sees Esc first (its event monitor) and cancels the capture instead.
        .background {
            Button("Close Settings", action: closeWindow)
                .keyboardShortcut(.cancelAction)
                .frame(width: 0, height: 0)
                .opacity(0)
                .accessibilityHidden(true)
        }
        // Over the viewer when that's in the Mac's own full screen, and not on the desktop.
        .background { JoinsFullScreen().frame(width: 0, height: 0).accessibilityHidden(true) }
        .onDisappear {
            // ⌘W / traffic light / Esc: flush any edit still sitting in the debounce
            // window (a no-op when clean), then tell the core the window is gone (it
            // clears its dialog-open state so the slideshow resumes, and drops the
            // Shortcuts draft).
            applyTask?.cancel()
            applyTask = nil
            model.settingsEdited(draft.toForm())
            model.settingsClosed()
            loaded = false
        }
    }

    /// A tab-bar label whose icon is a pre-configured NSImage symbol rather than
    /// `Label(_, systemImage:)`. The SwiftUI form resolves the symbol's metrics from the
    /// environment, which isn't final until the window is on screen — so the icons first
    /// rendered slightly small/low and visibly snapped up ~1pt on the first re-render
    /// (first tab switch or key-state change; window resizes never trip it). A fixed
    /// NSImage has nothing left to re-resolve, so the first render is already the
    /// settled one. `.medium` scale was measured pixel-identical to the rendering
    /// AppKit itself settles on (screenshot-diff verified); `.large` sits 2pt taller.
    private func tabLabel(_ title: String, symbol: String) -> some View {
        Label {
            Text(title)
        } icon: {
            Image(nsImage: Self.tabIcon(symbol))
        }
    }

    private static func tabIcon(_ name: String) -> NSImage {
        let img = NSImage(systemSymbolName: name, accessibilityDescription: nil)
            ?? NSImage()
        return img.withSymbolConfiguration(.init(pointSize: 0, weight: .regular, scale: .medium))
            ?? img
    }

    /// Trailing-edge debounce for the auto-apply: each change restarts a 250 ms timer;
    /// only the last state of a slider drag / color scrub reaches `settings_edited`.
    private func scheduleApply() {
        applyTask?.cancel()
        applyTask = Task {
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled else { return }
            model.settingsEdited(draft.toForm())
        }
    }

    /// Sections mirror the egui General tab (parity, owner request): Navigation = the
    /// hold-to-blaze sliders + scroll wheel + slideshow interval; Startup = window mode +
    /// the recursive-open default. Appearance is its own tab (egui's Display tab).
    private var generalPane: some View {
        Form {
            Section("Navigation") {
                labeledSlider(
                    "Start speed", value: $draft.startSpeed, in: 1...60,
                    format: "%.0f images/s"
                )
                labeledSlider("Ramp up over", value: $draft.rampSecs, in: 0...30, format: "%.1f s")
                labeledSlider(
                    "Max speed", value: $draft.maxFps, in: 1...draft.refreshHz,
                    format: draft.maxFps >= draft.refreshHz ? "display refresh" : "%.0f images/s"
                )
                labeledSlider(
                    "Hold delay", value: $draft.holdDelayMs, in: 0...2000, format: "%.0f ms"
                )
                Picker(selection: $draft.passingDate) {
                    Text("Off").tag(PassingDateFormat.Style.off.rawValue)
                    Text("System format (\(PassingDateFormat(.system).example))")
                        .tag(PassingDateFormat.Style.system.rawValue)
                    ForEach([PassingDateFormat.Style.iso, .monthFirst, .dayFirst], id: \.rawValue) {
                        Text(PassingDateFormat($0).example).tag($0.rawValue)
                    }
                } label: {
                    Text("Dates while moving fast")
                    Text("When a photo was taken, or its file was last changed.")
                }
                .pickerStyle(.menu)
                Picker("Scroll wheel", selection: $draft.scrollAction) {
                    Text("Pan").tag(0)
                    Text("Zoom").tag(1)
                }
                .pickerStyle(.segmented)
                LabeledContent("Slideshow interval") {
                    HStack(spacing: 6) {
                        TextField(
                            "Slideshow interval",
                            value: slideshowIntervalBinding,
                            format: .number.precision(.fractionLength(0...1))
                        )
                        .labelsHidden()
                        // Grouped forms render text fields borderless (invisible as an
                        // input); the rounded border makes it read as a field.
                        .textFieldStyle(.roundedBorder)
                        .multilineTextAlignment(.trailing)
                        .frame(width: 64)
                        Text("s")
                            .foregroundStyle(.secondary)
                    }
                }
                Toggle(isOn: $draft.slideshowMotion) {
                    Text("Play videos and Live Photos in slideshows")
                    Text("A video plays to its end. Space goes on to the next photo.")
                }
                Picker("Hide idle pointer", selection: $draft.cursorAutoHide) {
                    Text("Always").tag(0)
                    Text("Videos and slideshows").tag(1)
                    Text("Never").tag(2)
                }
                .pickerStyle(.menu)
                .help("Hide the pointer after three seconds over the picture. Move it to show it again.")
            }
            Section("Startup") {
                Picker("Window mode", selection: $draft.startupMode) {
                    Text("Fullscreen").tag(0)
                    Text("Windowed").tag(1)
                    Text("Remember last").tag(2)
                }
                .pickerStyle(.segmented)
                Picker(selection: $draft.escFullscreen) {
                    Text("Quit Blaze").tag(0)
                    Text("Ask first").tag(1)
                    Text("Leave full screen").tag(2)
                } label: {
                    Text("Esc in full screen")
                    Text("In a window, Esc always quits.")
                }
                .pickerStyle(.menu)
                Picker(selection: $draft.copyPhoto) {
                    Text("Ask first").tag(0)
                    Text("Image only").tag(1)
                    Text("Complete original file").tag(2)
                } label: {
                    Text("Copying a photo")
                    Text("The original file can include its location and camera details.")
                }
                .pickerStyle(.menu)
                Toggle("Include subfolders when opening a folder", isOn: $draft.recursive)
                // "Current image's folder" is deliberately not "last used folder": the
                // dialog follows what you're *viewing* (archive → its containing folder,
                // nothing open → the last-used folder, then Pictures) and never the OS's
                // own last-browsed memory (a privacy trace) — `engine::picker_start_dir`.
                Picker("Open files in", selection: $draft.pickerFixed) {
                    Text("Current image's folder").tag(false)
                    Text("A pinned folder").tag(true)
                }
                .pickerStyle(.radioGroup)
                .help("Pinning a folder clears the last folder Blaze remembered and stops it from saving new ones.")
                // Always present — a row that appears/disappears would change the
                // pane's fixed height. Unpinned, it shows (grayed, Choose… disabled)
                // the current image's folder the picker will actually use.
                HStack {
                    Text(pickerFolderDisplay)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .foregroundStyle(
                            draft.pickerFixed && !draft.pickerDir.isEmpty
                                ? .primary : .secondary)
                    Spacer()
                    Button("Choose…") { choosePinnedFolder() }
                        .disabled(!draft.pickerFixed)
                    GuideLink(title: "Where the file picker starts", destination: Documentation.filePicker)
                }
                // Sparkle auto-update (task #65) — a launch-time behavior, so it lives at the
                // foot of Startup rather than in its own section. Written straight to Sparkle
                // (not `draft`); the second toggle only applies while the first is on.
                Toggle("Automatically check for updates", isOn: Binding(
                    get: { autoUpdateCheck },
                    set: {
                        autoUpdateCheck = $0
                        Updater.shared.automaticallyChecksForUpdates = $0
                        model.followUpdateSetting()
                    }
                ))
                Toggle("Download and install updates automatically", isOn: Binding(
                    get: { autoUpdateInstall },
                    set: { autoUpdateInstall = $0; Updater.shared.automaticallyDownloadsUpdates = $0 }
                ))
                .disabled(!autoUpdateCheck)
            }
            Section("Photos Library") {
                Picker(selection: $draft.libraryDownloads) {
                    Text("Conserve disk space").tag(0)
                    Text("Automatic").tag(1)
                    Text("Full quality").tag(2)
                } label: {
                    Text("Photos from iCloud")
                    Text(libraryDownloadsNote)
                }
                .pickerStyle(.menu)
            }
            // "Set as default" — the one affordance that spares the user a manual
            // Get Info ▸ "Change All…" per file type. One click sets Blaze Viewer as the
            // default handler for every supported image type at once (which also flips
            // the Quick Look "Open with" button — same LaunchServices setting). The row
            // count never changes (fixed pane height): the button just disables and the
            // caption re-words. ADR-018 holds — it only ever runs on this explicit click.
            Section("File Associations") {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Default image viewer")
                        Text(defaultViewerSubline)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 12)
                    Button("Set as Default") { setAsDefaultViewer() }
                        .disabled(isDefaultViewer || settingDefault || isAppTranslocated)
                }
            }
        }
        .formStyle(.grouped)
    }

    /// What the choice does. Always two lines, so the pane keeps its height.
    private var libraryDownloadsNote: String {
        switch draft.libraryDownloads {
        case 0: "Shows smaller copies. The original loads when you zoom in or use a photo."
        case 2: "Loads the original of each photo you view and the next three. Photos keeps them on this Mac."
        default: "Loads the original of each photo you view, and often the next. Photos keeps them on this Mac."
        }
    }

    /// The Appearance tab — egui's Display tab mirrored: how an image is framed and how
    /// the chrome around it looks.
    private var appearancePane: some View {
        Form {
            Section("Appearance") {
                // System/Light/Dark (#46): drives the HUD scheme, which background fills
                // the view, and — via NSApp.appearance — the app's own chrome.
                Picker("Theme", selection: $draft.appearanceMode) {
                    Text("System").tag(0)
                    Text("Light").tag(1)
                    Text("Dark").tag(2)
                }
                .pickerStyle(.segmented)
                Picker("Default scale", selection: $draft.scaleMode) {
                    Text("Fit").tag(0)
                    Text("Fill").tag(1)
                    Text("Original").tag(2)
                }
                .pickerStyle(.segmented)
                ColorPicker(
                    "Background (dark)", selection: $draft.letterbox, supportsOpacity: false
                )
                ColorPicker(
                    "Background (light)", selection: $draft.letterboxLight, supportsOpacity: false
                )
                // The 3D model look (task #153): the colour of a model whose file colours
                // nothing (a 3MF's own filament colours win), and how fast `P` spins one.
                ColorPicker(
                    "3D model color", selection: $draft.modelColor, supportsOpacity: false
                )
                // Task #171: the faces a `difference()` cuts in an OpenSCAD design. Defaults to
                // OpenSCAD's own green.
                ColorPicker(
                    "OpenSCAD cut color", selection: $draft.modelCutColor, supportsOpacity: false
                )
                .help("The surfaces a difference() cuts into an OpenSCAD design")
                labeledSlider(
                    "3D model spin speed", value: $draft.modelSpinRpm, in: 0.25...20, step: 0.25,
                    format: "%g rpm"
                )
                labeledSlider(
                    "Panel opacity", value: $draft.panelOpacity, in: 50...100, format: "%.0f%%"
                )
                Toggle(isOn: $draft.glassToolbar) {
                    Text("Transparent toolbar")
                    Text("Images and videos extend under a translucent toolbar when zoomed or filled")
                }
            }
            // The one-line info readout (`i`): whether it starts shown, where it sits, and
            // which fields it lists. `i` still toggles it live regardless of the default.
            Section("Image Info") {
                Toggle("Show image info by default", isOn: $draft.showImageInfo)
                Picker("Position", selection: $draft.infoLineAlign) {
                    Text("Left").tag(0)
                    Text("Center").tag(1)
                    Text("Right").tag(2)
                }
                .pickerStyle(.segmented)
                // Field toggles apply live; the last enabled one can't be turned off (an empty
                // line reads as a bug), so there's always something to show. Folder is prepended
                // to the filename with a "/".
                Toggle("Folder", isOn: infoFieldBinding(\.infoShowFolder))
                Toggle("Filename", isOn: infoFieldBinding(\.infoShowFilename))
                Toggle("Resolution", isOn: infoFieldBinding(\.infoShowResolution))
                Toggle("Codec", isOn: infoFieldBinding(\.infoShowCodec))
            }
        }
        .formStyle(.grouped)
    }

    /// How many of the info fields are on — used to forbid turning off the last one.
    private var infoFieldsEnabledCount: Int {
        (draft.infoShowFolder ? 1 : 0)
            + (draft.infoShowFilename ? 1 : 0)
            + (draft.infoShowResolution ? 1 : 0)
            + (draft.infoShowCodec ? 1 : 0)
    }

    /// A toggle binding for one info field that refuses to turn off the last remaining field.
    private func infoFieldBinding(_ keyPath: WritableKeyPath<SettingsDraft, Bool>) -> Binding<Bool>
    {
        Binding(
            get: { draft[keyPath: keyPath] },
            set: { on in
                if !on && draft[keyPath: keyPath] && infoFieldsEnabledCount <= 1 { return }
                draft[keyPath: keyPath] = on
            }
        )
    }

    /// The **AI** tab (task #44): the description backend, endpoint/model, prompt, response
    /// length, and the auto-describe / speak toggles, plus a Test-connection probe. Mirrors
    /// the egui shell's AI tab. Off + local by default (privacy #2 / ADR-018).
    private var aiPane: some View {
        Form {
            Section("Image Descriptions") {
                Picker("Backend", selection: $draft.describeBackend) {
                    Text("Auto").tag(0)
                    Text("Apple on-device").tag(1)
                    Text("Local endpoint").tag(2)
                }
                .pickerStyle(.segmented)
                // Which model Auto / Apple will actually use, and why not when it can't. Asked every few
                // seconds (a cheap read), so the line changes by itself when the model is ready, or
                // when someone comes back from changing Siri's language.
                if onDeviceStatusLine != nil {
                    TimelineView(.periodic(from: .now, by: 3)) { _ in
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            if OnDeviceDescriber.modelComing()
                                == OnDeviceReadiness.Coming.byItself.rawValue
                            {
                                ProgressView().controlSize(.small)
                                    .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 3 }
                            }
                            Text(OnDeviceReadiness.linked(onDeviceStatusLine ?? ""))
                                .font(.caption).foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                if draft.describeBackend != 1 {
                    // Rounded border so it doesn't read as a borderless label next to the
                    // native-bezeled ComboBox below (same reasoning as the slideshow field).
                    TextField(
                        "Endpoint URL", text: $draft.describeEndpoint,
                        prompt: Text("http://localhost:1234/v1"))
                        .textFieldStyle(.roundedBorder)
                    // The dropdown fills from the last probe; picking a row sets the field.
                    ComboBox(
                        text: $draft.describeModel,
                        placeholder: "(loaded model)",
                        name: "Model",
                        options: [Self.comboClearRow] + describeModels.map(Self.comboRowLabel),
                        resolve: Self.resolveComboSelection
                    )
                    HStack(spacing: 8) {
                        Button("Test & list models") { runConnTest() }
                            .disabled(connTesting || draft.describeEndpoint.isEmpty)
                        if connTesting { ProgressView().controlSize(.small) }
                        if let r = connResult {
                            Text(r.message)
                                .font(.caption)
                                .foregroundStyle(r.ok ? Color.accentColor : Color.red)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer()
                    }
                }
                Picker("Response length", selection: $draft.describeLength) {
                    Text("Brief").tag(0)
                    Text("Standard").tag(1)
                    Text("Detailed").tag(2)
                }
                .pickerStyle(.segmented)
                Toggle("Auto-describe while the panel is open", isOn: $draft.describeAuto)
                Toggle("Speak descriptions", isOn: $draft.speakDescriptions)
            }
            Section("Prompt") {
                // TextEditor has no macOS rounded-corner preset (RoundedBorderTextEditorStyle
                // is iOS-only), so its default square-cornered fill clashes with the grouped
                // Form's rounded card; clip it to a smaller nested radius instead — same
                // .textBackgroundColor so this only changes the corners, not the color.
                ZStack(alignment: .topLeading) {
                    TextEditor(text: $draft.describePrompt)
                        .frame(minHeight: 84)
                        .font(.body)
                        .scrollContentBackground(.hidden)
                        .accessibilityLabel("Prompt")
                    if draft.describePrompt.isEmpty {
                        Text(verbatim: describe_instruction(draft.describeMaxTokens).toString())
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(5)
                            .allowsHitTesting(false)
                    }
                }
                .background(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .fill(Color(nsColor: .textBackgroundColor))
                )
                Text("Leave blank to use the prompt for the selected response length. "
                    + "Custom prompts can use {filename} {folder} {datetime} {camera} {location} {context}. "
                    + "Summaries of text files don't use this prompt.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            Section {
                Text("Apple's on-device model runs on this Mac, and nothing is sent anywhere. "
                    + "With a model server, images are sent to the address you set above, so "
                    + "keep it local (this Mac or your own network) and one you trust. With "
                    + "auto-describe on, each image is sent automatically. Unless you write "
                    + "your own prompt, the names of the file and its folder, the date, the "
                    + "camera and the location go with it. A text file is sent only when you "
                    + "ask for its summary, with its name, and no more than its first 4,000 "
                    + "letters. Online services may keep all of this and use it to train.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        // A fresh endpoint invalidates the last probe result.
        .onChange(of: draft.describeEndpoint) { connResult = nil }
        // Fires once, the first time this tab is actually looked at — not on every
        // Settings open — so the local-network permission prompt has a legible cause
        // ("I opened AI settings") instead of ambushing a General/Shortcuts visit.
        .onAppear { autoListModelsIfNeeded() }
        // macOS's Local Network permission has no live "just granted" callback for a
        // plain socket connection (only Apple's Network.framework gets that). Coming
        // back to the app is the closest proxy — the user likely just answered the
        // system prompt, or went to System Settings to flip it on — so retry once.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            guard !retriedModelsOnActivate else { return }
            retriedModelsOnActivate = true
            autoListModelsIfNeeded()
        }
    }

    /// The caption under the Backend picker: what Auto / Apple on-device uses on this Mac,
    /// mirroring the core's policy (`describer_from_settings`). `nil` for Local endpoint.
    private var onDeviceStatusLine: String? {
        let reason = OnDeviceDescriber.unavailableReason()
        switch draft.describeBackend {
        case 1:
            return reason
                ?? "Descriptions come from Apple's on-device model. Images never leave this Mac."
        case 0:
            if let reason {
                return reason + " Auto uses the model server below."
            }
            return "Auto uses Apple's on-device model, so images never leave this Mac. Choose "
                + "Local endpoint to use the model server below instead."
        default:
            return nil
        }
    }

    /// Display-only marker mirroring the Rust `looks_like_vision_model` heuristic (the fetched
    /// list is already vision-first sorted by the core; this just badges the usable ones).
    private static func isLikelyVisionModel(_ id: String) -> Bool {
        let s = id.lowercased()
        return ["vl", "vision", "llava", "pixtral", "moondream", "vlm", "bakllava", "cogvlm",
                "internvl"].contains { s.contains($0) }
    }

    /// The Model combo box's reset-to-default row and the vision badge — `ComboBox` itself
    /// is a plain native combo box with no notion of either; only this one call site does.
    private static let comboClearRow = "(loaded model)"
    private static let comboVisionBadge = "  ◆ vision"

    private static func comboRowLabel(for id: String) -> String {
        isLikelyVisionModel(id) ? id + comboVisionBadge : id
    }

    private static func resolveComboSelection(_ row: String) -> String {
        if row == comboClearRow { return "" }
        if row.hasSuffix(comboVisionBadge) { return String(row.dropLast(comboVisionBadge.count)) }
        return row
    }

    /// Fires the Test-connection probe once, right after the draft loads, so opening the AI
    /// tab with a local endpoint already configured shows its model list immediately —
    /// without this, a first-time user has to open the Model dropdown, find it empty, and
    /// only then discover "Test & list models" separately fills it.
    private func autoListModelsIfNeeded() {
        guard describeModels.isEmpty, draft.describeBackend != 1, !draft.describeEndpoint.isEmpty
        else { return }
        runConnTest()
    }

    /// Run the Test-connection probe off the main thread (the FFI call blocks on a socket),
    /// then land the result on the main actor. Extracts primitives inside the detached task
    /// so nothing non-`Sendable` crosses the boundary.
    private func runConnTest() {
        let url = draft.describeEndpoint
        connTesting = true
        connResult = nil
        Task {
            let result = await Task.detached(priority: .userInitiated) { () -> (Bool, String, String) in
                let r = probe_describe_endpoint(RustString(url))
                return (r.ok, r.message.toString(), r.models.toString())
            }.value
            connTesting = false
            connResult = ConnResult(ok: result.0, message: result.1)
            describeModels = result.2.split(separator: "\n").map(String.init)
        }
    }

    /// The folder line under "Open files in": pinned → the chosen folder (or a
    /// placeholder), unpinned → the current image's folder the picker will use.
    private var pickerFolderDisplay: String {
        if draft.pickerFixed {
            return draft.pickerDir.isEmpty ? "No folder chosen" : draft.pickerDir
        }
        return currentImageFolder.isEmpty ? "No image open" : currentImageFolder
    }

    /// The slideshow-interval field, clamped on commit to the same 0.1–60 s range the
    /// core enforces (`slideshow::clamp_interval`) so a typed out-of-range value never
    /// sits in the field disagreeing with what actually got saved.
    private var slideshowIntervalBinding: Binding<Double> {
        Binding(
            get: { draft.slideshowInterval },
            set: { draft.slideshowInterval = min(max($0, 0.1), 60) }
        )
    }

    private func labeledSlider(
        _ label: String, value: Binding<Double>, in range: ClosedRange<Double>,
        step: Double? = nil, format: String
    ) -> some View {
        // `step` snaps the value, never the control: a stepped `Slider` draws a tick mark for
        // every step (79 of them for a quarter-rpm spin speed, a grey smear) and swaps to the
        // notched knob, so it looks like no other slider here.
        let snapped = step.map { step in
            Binding(
                get: { value.wrappedValue },
                set: { value.wrappedValue = ($0 / step).rounded() * step })
        } ?? value
        // `LabeledContent` puts the label in the Form's label column and the slider in its
        // content column, so every slider gets the same width whatever its label's length
        // (as a bare HStack, a long label squeezed its own slider shorter).
        // What's printed beside the slider is its value for a screen reader as well, which otherwise hears "120" for "display refresh".
        let printed = format.contains("%") ? String(format: format, value.wrappedValue) : format
        return LabeledContent {
            HStack {
                Slider(value: snapped, in: range)
                    .accessibilityValue(printed)
                Text(printed)
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .frame(width: 110, alignment: .trailing)
            }
        } label: {
            Text(label)
        }
    }

    // MARK: - Default image viewer (file associations)

    /// The image content types Blaze Viewer offers to become the default handler for.
    /// Resolved from the file extensions it decodes (mirrors the Info.plist associations)
    /// so each **concrete** type is set individually — crucially the per-vendor RAW UTIs
    /// (`com.sony.arw-raw-image`, …), which the `public.camera-raw-image` umbrella in the
    /// plist does *not* cascade to. Archives (zip/7z) are deliberately omitted: a photo
    /// viewer shouldn't seize the default unzip handler. Built once; an extension this
    /// macOS doesn't recognize resolves to a dynamic type and is dropped — you can't be
    /// the default for a type the system has no UTI for.
    private static let defaultTargetTypes: [UTType] = {
        let exts = [
            // Mainstream image formats.
            "jpg", "jpeg", "jpe", "jfif", "png", "gif", "tiff", "tif", "bmp", "dib",
            "ico", "webp", "jxl", "svg", "svgz", "tga", "heic", "heif", "hif", "avif",
            // RAW — concrete per-vendor types (the umbrella UTI won't cover these).
            "arw", "nef", "cr2", "cr3", "dng", "raf", "rw2", "orf", "srw", "pef",
        ]
        var seen = Set<String>()
        var types: [UTType] = []
        for ext in exts {
            guard let t = UTType(filenameExtension: ext), !t.isDynamic else { continue }
            if seen.insert(t.identifier).inserted { types.append(t) }
        }
        return types
    }()

    /// True once every supported image type opens in Blaze Viewer.
    private var isDefaultViewer: Bool {
        !Self.defaultTargetTypes.isEmpty && defaultTypeCount == Self.defaultTargetTypes.count
    }

    /// Re-read, from LaunchServices, how many of the target types currently point at this
    /// app, plus whether we're running App-Translocated. Cheap (one lookup per type);
    /// called on open and after a Set. Identity is by bundle id, so a second copy of
    /// Blaze Viewer elsewhere on disk isn't mistaken for us.
    private func refreshDefaultViewerState() {
        isAppTranslocated = Bundle.main.bundleURL.path.contains("/AppTranslocation/")
        let myID = Bundle.main.bundleIdentifier
        defaultTypeCount = Self.defaultTargetTypes.reduce(into: 0) { count, type in
            if let url = NSWorkspace.shared.urlForApplication(toOpen: type),
                Bundle(url: url)?.bundleIdentifier == myID {
                count += 1
            }
        }
    }

    /// The caption under "Default image viewer": translocated → move-first hint; else
    /// full / none / partial — never changing the row count (the pane height is fixed).
    private var defaultViewerSubline: String {
        if isAppTranslocated {
            return "Move \(appName) to your Applications folder to set it as the default."
        }
        if isDefaultViewer {
            return "\(appName) opens JPEG, PNG, HEIC, RAW, and more — including Quick Look."
        }
        if defaultTypeCount == 0 {
            return "Open JPEG, PNG, HEIC, RAW, and more in \(appName)."
        }
        return "\(appName) opens \(defaultTypeCount) of \(Self.defaultTargetTypes.count) image types."
    }

    /// One click → Blaze Viewer becomes the default for every supported image type. Setting
    /// a *document*-type default (unlike the default browser/mail role) is silent, so this
    /// flips both Finder double-click and the Quick Look "Open with" button with no system
    /// prompt. Each type is set individually (see `defaultTargetTypes`); a per-type failure
    /// (e.g. a UTI this macOS doesn't fully register) is skipped, then we re-read state.
    private func setAsDefaultViewer() {
        guard !isAppTranslocated else { return }
        let appURL = Bundle.main.bundleURL
        settingDefault = true
        Task {
            for type in Self.defaultTargetTypes {
                try? await NSWorkspace.shared.setDefaultApplication(at: appURL, toOpen: type)
            }
            settingDefault = false
            refreshDefaultViewerState()
        }
    }

    private func choosePinnedFolder() {
        let panel = NSOpenPanel()
        defer { CoreModel.forgetPanelFolderMemory() }
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        if panel.runModal() == .OK, let url = panel.url {
            draft.pickerDir = url.path
        }
    }

    private func closeWindow() {
        NSApp.keyWindow?.performClose(nil)
    }
}

/// The NS2.6 keybinding editor: every command with a Primary and Secondary chord slot.
/// Clicking a slot arms capture — an app-local `NSEvent` monitor swallows the next key
/// (so a captured ⌘Q can't quit the app and Space can't advance the photo), maps it
/// through the same Carbon→`BlazeKey` table the viewer uses, and lands the edit on the
/// Rust-side draft (which owns the steal-from-prior-owner semantics) — then commits it
/// live (`keymapCommit`, auto-save). Esc cancels the capture; a
/// bare-modifier press waits for a real key (modifiers arrive as `flagsChanged`, not
/// `keyDown`, so the monitor never sees them). Esc itself is not rebindable through
/// capture — a recorded punt (see ns2-shortcut-capture-notes.md).
struct ShortcutsPane: View {
    let model: CoreModel

    @State private var groups: [CoreModel.ShortcutGroup] = []
    @State private var displays: [String: [String]] = [:]
    @State private var armed: Armed?
    /// The Settings window, noted when a shortcut begins to wait for its key.
    @State private var armedIn: NSWindow?
    /// The key just pressed is one of the Mac's shortcuts and can't be given to a command.
    @State private var macsKey = false
    @State private var note = ""
    @State private var monitor: Any?

    struct Armed: Equatable {
        let id: String
        let slot: Int
    }

    var body: some View {
        Form {
            ForEach(groups) { group in
                Section(group.title) {
                    ForEach(group.commands) { cmd in
                        HStack {
                            if cmd.menuChord.isEmpty {
                                Text(cmd.label)
                            } else {
                                // ⌘-accelerators live in the menu bar, not the keymap
                                // — surface them so the row doesn't imply the editable
                                // slots are the only shortcuts (⌘C copies too).
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(cmd.label)
                                    Text("\(cmd.menuChord) in the menu")
                                        .font(.caption)
                                        .foregroundStyle(.tertiary)
                                }
                            }
                            Spacer()
                            // Armed: the prompt replaces the armed slot's own button
                            // in place (same width), and Clear appears at intrinsic
                            // width in the spacer gutter LEFT of the slot columns —
                            // so the fixed columns, the other slot's chord, and the
                            // label all hold perfectly still (owner refinement).
                            if let a = armed, a.id == cmd.id {
                                Button("Clear") {
                                    model.keymapClear(id: a.id, slot: a.slot)
                                    model.keymapCommit()
                                    note = ""
                                    disarm()
                                    reload()
                                }
                                .controlSize(.small)
                            }
                            slotView(cmd.id, 0, cmd.label)
                            slotView(cmd.id, 1, cmd.label)
                        }
                    }
                }
            }
            Section {
                Button("Reset Shortcuts to Defaults") {
                    model.keymapResetDefaults()
                    model.keymapCommit()
                    note = ""
                    disarm()
                    reload()
                }
                .frame(maxWidth: .infinity, alignment: .center)
            }
        }
        .formStyle(.grouped)
        // The capture prompt / steal note floats over the list as a material capsule,
        // shown only when there's something to say — not a permanently reserved strip
        // above the Form (that strip left a dead band under the tab bar that scrolling
        // rows clipped into), and not a conditional one (appearing would shift every
        // row down). Floating: nothing moves, and the Form fills the pane like General.
        .overlay(alignment: .top) {
            if armed != nil || !note.isEmpty {
                Text(armed != nil ? (macsKey ? Self.macsKeyPrompt : "Press a key to bind it. Esc cancels.") : note)
                    .font(.callout)
                    .foregroundStyle(armed != nil ? Color.accentColor : Color.secondary)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 5)
                    .background(.regularMaterial, in: Capsule())
                    .padding(.top, 10)
            }
        }
        .onAppear {
            groups = model.keymapGroups()
            reload()
        }
        // The keyboard layout was changed: the keys are called by what they print on the new one.
        .onChange(of: model.printedKeys) { reload() }
        .onDisappear { disarm() }
    }

    /// Every chord button's label width. Fixing the *label* (not an outer `.frame`,
    /// which only reserves space around an intrinsic-width bezel) makes every bezel
    /// identical, so the two slots form straight columns across rows — the "crooked
    /// teeth" fix. The compact Mac key glyphs (`key_symbol`) keep even modifier-heavy
    /// chords inside this width.
    private static let slotWidth: CGFloat = 72

    /// One chord slot. Idle: a button showing the bound chord (a dimmed "Set"/"Add"
    /// when empty) — clicking arms capture. Armed: the "Press a key…" prompt in the
    /// slot's own position at the same fixed width (click = cancel); the row adds
    /// Clear in the gutter to the left of the slot columns.
    ///
    /// `command`: the row's name, for a screen reader. The button shows only its key, and there are over a hundred "Add" in the list.
    @ViewBuilder
    private func slotView(_ id: String, _ slot: Int, _ command: String) -> some View {
        if armed == Armed(id: id, slot: slot) {
            Button {
                disarm()
            } label: {
                Text("Press a key…").frame(width: Self.slotWidth)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.small)
            .accessibilityLabel("Press a key for \(command)")
        } else {
            let display = displays[id]?[slot] ?? ""
            Button {
                arm(id, slot)
            } label: {
                // Dim the empty-slot placeholders. The style must sit on the Text
                // itself — on a bordered macOS button, a foregroundStyle applied
                // outside the Button is overridden by the style's label rendering.
                Text(display.isEmpty ? (slot == 0 ? "Set" : "Add") : display)
                    .foregroundStyle(display.isEmpty ? .tertiary : .primary)
                    .frame(width: Self.slotWidth)
            }
            .controlSize(.small)
            .accessibilityLabel(Self.slotName(command, display, first: slot == 0))
        }
    }

    /// What a screen reader calls one of a command's two shortcut buttons: the command first, then its key, or what the empty one is for.
    static func slotName(_ command: String, _ key: String, first: Bool) -> String {
        key.isEmpty ? "\(first ? "Set" : "Add") a shortcut for \(command)" : "\(command), \(key)"
    }

    static let macsKeyPrompt = "Shortcuts with the Globe key belong to macOS. Press another key. Esc cancels."

    /// Whether a key press is for the shortcut that's waiting: only one pressed in the window the wait began in. The
    /// monitor sees every key the app gets, and a password typed into the viewer's sheet meanwhile had its first
    /// letter saved as a shortcut.
    static func takes(keyIn pressed: NSWindow?, armedIn settings: NSWindow?) -> Bool {
        pressed != nil && pressed === settings
    }

    private func arm(_ id: String, _ slot: Int) {
        armed = Armed(id: id, slot: slot)
        macsKey = false
        // The click that asks for a key was in this window.
        armedIn = NSApp.keyWindow
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            capture(event)
        }
    }

    private func disarm() {
        armed = nil
        armedIn = nil
        if let m = monitor {
            NSEvent.removeMonitor(m)
            monitor = nil
        }
    }

    private func capture(_ event: NSEvent) -> NSEvent? {
        guard let a = armed, Self.takes(keyIn: event.window, armedIn: armedIn) else { return event }
        // A key the Carbon table can't name can't form a persistable binding — swallow
        // it and stay armed for one the keymap can express (egui parity).
        guard let position = KeyMap.blazeKeyName(for: event.keyCode) else { return nil }
        if position == "Escape" {
            disarm() // cancel, leave the binding unchanged
            return nil
        }
        // The Globe key with a letter would be taken down as the plain letter, which isn't what was pressed and isn't
        // what works: in the viewer that press is the Mac's.
        if MacShortcut.owns(event, in: NSApp.mainMenu) {
            macsKey = true
            return nil
        }
        macsKey = false
        let f = event.modifierFlags
        // What it records is what works: with ⌘ or ⌃, the key that the letter on it names (task #343).
        let (printed, command) = KeyPrint.printed(for: event)
        let name = KeyPrint.name(position, printing: printed, command: command)
        if model.keymapCapture(
            id: a.id, slot: a.slot, key: name,
            ctrl: f.contains(.control), shift: f.contains(.shift),
            alt: f.contains(.option), logo: f.contains(.command)
        ) {
            model.keymapCommit()
            note = model.keymapNote()
            disarm()
            reload()
        }
        return nil // swallowed: a captured chord must never reach the app/menu
    }

    private func reload() {
        var d: [String: [String]] = [:]
        for group in groups {
            for cmd in group.commands {
                d[cmd.id] = [
                    model.keymapSlotDisplay(id: cmd.id, slot: 0),
                    model.keymapSlotDisplay(id: cmd.id, slot: 1),
                ]
            }
        }
        displays = d
    }
}

/// A Swift-native mirror of `SettingsFormFfi` (Doubles/Color for SwiftUI controls). The
/// encodings match the FFI struct: scroll 0 pan / 1 zoom; scale 0 fit / 1 fill / 2
/// original; startup 0 fullscreen / 1 windowed / 2 remember. Equatable so the window's
/// auto-save `onChange(of: draft)` can watch the whole draft at once.
private extension View {
    /// The one Settings-window size (task #58). Grouped `Form`s can't be auto-measured — a
    /// `.fixedSize` grouped Form reports only ~one viewport and goes blind past it, and with no
    /// fixed height it collapses — so the honest call is a single fixed size for every tab, sized
    /// to the tallest normal tab (AI, ~645) so nothing clips. General & Appearance get a little
    /// bottom padding; Shortcuts is genuinely taller than any screen, so its Form scrolls.
    /// Clamped to the screen for small displays. USER-resizing remains punted (see git history).
    func settingsTab(cap: CGFloat) -> some View {
        // 693, not 648: at 648 the General tab did not quite fit on open and started
        // scrolled (owner, 2026-07-15). The window is otherwise fixed — resizing it was
        // punted after five failed attempts, so the height is chosen here or nowhere.
        frame(width: 560, height: min(693, cap))
    }
}

struct SettingsDraft: Equatable {
    var startSpeed: Double = 2
    var rampSecs: Double = 5
    var maxFps: Double = 60
    var refreshHz: Double = 60
    var holdDelayMs: Double = 250
    var scrollAction = 0
    var recursive = true
    var scaleMode = 0
    var appearanceMode = 0
    var infoLineAlign = 2  // 0 left / 1 center / 2 right (task #54)
    var showImageInfo = false  // info line's launch default (task #54)
    var glassToolbar = true  // transparent toolbar (task #59)
    var infoShowFolder = false
    var infoShowFilename = true
    var infoShowResolution = true
    var infoShowCodec = true
    var letterbox: Color = .black
    var letterboxLight: Color = .white
    var panelOpacity: Double = 92
    var modelColor: Color = Color(red: 200 / 255, green: 204 / 255, blue: 210 / 255)
    var modelCutColor: Color = Color(red: 157 / 255, green: 203 / 255, blue: 81 / 255)
    var modelSpinRpm: Double = 5
    var startupMode = 2
    var escFullscreen = 1
    var copyPhoto = 0
    var libraryDownloads = 1
    var passingDate = 1  // PassingDateFormat.Style
    var slideshowInterval: Double = 4
    var slideshowMotion = false
    var deinterlace = true
    var movieNightMode = false
    var soundPicture = 0  // the core's SoundPicture
    var continuousEpisodes = false
    var cursorAutoHide = 1
    var pickerFixed = false
    var pickerDir = ""
    var muteLiveAudio = false
    // AI image descriptions (task #44). backend 0 Auto / 1 Apple / 2 Local; length is a
    // preset index (0 Brief / 1 Standard / 2 Detailed) into `describeLengthPresets`.
    var describeBackend = 0
    var describeEndpoint = "http://localhost:1234/v1"
    var describeModel = ""
    var describePrompt = ""
    var describeLength = 1
    var describeAuto = false
    var speakDescriptions = false

    init() {}

    init(form: SettingsFormFfi) {
        startSpeed = Double(form.start_speed)
        rampSecs = Double(form.ramp_secs)
        maxFps = Double(form.max_fps)
        refreshHz = Double(form.refresh_hz)
        holdDelayMs = Double(form.hold_delay_ms)
        scrollAction = Int(form.scroll_action)
        recursive = form.recursive
        scaleMode = Int(form.scale_mode)
        appearanceMode = Int(form.appearance_mode)
        infoLineAlign = Int(form.info_line_align)
        showImageInfo = form.show_image_info
        glassToolbar = form.glass_toolbar
        infoShowFolder = form.info_show_folder
        infoShowFilename = form.info_show_filename
        infoShowResolution = form.info_show_resolution
        infoShowCodec = form.info_show_codec
        letterbox = Color(
            red: Double(form.letterbox_r) / 255.0,
            green: Double(form.letterbox_g) / 255.0,
            blue: Double(form.letterbox_b) / 255.0
        )
        letterboxLight = Color(
            red: Double(form.letterbox_light_r) / 255.0,
            green: Double(form.letterbox_light_g) / 255.0,
            blue: Double(form.letterbox_light_b) / 255.0
        )
        panelOpacity = Double(form.panel_opacity)
        modelColor = Color(
            red: Double(form.model_color_r) / 255.0,
            green: Double(form.model_color_g) / 255.0,
            blue: Double(form.model_color_b) / 255.0
        )
        modelCutColor = Color(
            red: Double(form.model_cut_color_r) / 255.0,
            green: Double(form.model_cut_color_g) / 255.0,
            blue: Double(form.model_cut_color_b) / 255.0
        )
        modelSpinRpm = Double(form.model_spin_rpm)
        startupMode = Int(form.startup_mode)
        escFullscreen = Int(form.esc_fullscreen)
        copyPhoto = Int(form.copy_photo)
        libraryDownloads = Int(form.library_downloads)
        passingDate = Int(form.passing_date)
        slideshowInterval = form.slideshow_interval_secs
        deinterlace = form.deinterlace
        movieNightMode = form.movie_night_mode
        soundPicture = Int(form.sound_picture)
        continuousEpisodes = form.continuous_episodes
        slideshowMotion = form.slideshow_motion
        cursorAutoHide = Int(form.cursor_auto_hide)
        pickerDir = form.picker_dir.toString()
        pickerFixed = form.picker_fixed
        muteLiveAudio = form.mute_live_audio
        describeBackend = Int(form.describe_backend)
        describeEndpoint = form.describe_endpoint.toString()
        describeModel = form.describe_model.toString()
        describePrompt = form.describe_prompt.toString()
        describeLength = SettingsDraft.lengthPresetIndex(form.describe_max_tokens)
        describeAuto = form.describe_auto
        speakDescriptions = form.speak_descriptions
    }

    /// Response-length presets (max_tokens) shown as Brief / Standard / Detailed — mirrors
    /// `blaze_app_core::prompt::LENGTH_PRESETS`.
    static let describeLengthPresets: [UInt32] = [256, 512, 1024]

    var describeMaxTokens: UInt32 {
        Self.describeLengthPresets[Swift.min(Swift.max(describeLength, 0), 2)]
    }

    /// Nearest preset index for a saved `max_tokens` (a hand-set value snaps).
    static func lengthPresetIndex(_ maxTokens: UInt32) -> Int {
        describeLengthPresets
            .enumerated()
            .min { abs(Int($0.element) - Int(maxTokens)) < abs(Int($1.element) - Int(maxTokens)) }?
            .offset ?? 1
    }

    func toForm() -> SettingsFormFfi {
        let rgb = NSColor(letterbox).usingColorSpace(.sRGB) ?? .black
        let rgbLight = NSColor(letterboxLight).usingColorSpace(.sRGB) ?? .white
        let rgbModel = NSColor(modelColor).usingColorSpace(.sRGB) ?? .gray
        let rgbCut = NSColor(modelCutColor).usingColorSpace(.sRGB) ?? .green
        return SettingsFormFfi(
            start_speed: Float(startSpeed),
            ramp_secs: Float(rampSecs),
            max_fps: UInt32(maxFps.rounded()),
            refresh_hz: UInt32(refreshHz.rounded()),
            hold_delay_ms: UInt32(holdDelayMs.rounded()),
            scroll_action: UInt8(scrollAction),
            recursive: recursive,
            scale_mode: UInt8(scaleMode),
            appearance_mode: UInt8(appearanceMode),
            info_line_align: UInt8(infoLineAlign),
            show_image_info: showImageInfo,
            glass_toolbar: glassToolbar,
            info_show_folder: infoShowFolder,
            info_show_filename: infoShowFilename,
            info_show_resolution: infoShowResolution,
            info_show_codec: infoShowCodec,
            letterbox_r: UInt8((rgb.redComponent * 255).rounded().clamped(0, 255)),
            letterbox_g: UInt8((rgb.greenComponent * 255).rounded().clamped(0, 255)),
            letterbox_b: UInt8((rgb.blueComponent * 255).rounded().clamped(0, 255)),
            letterbox_light_r: UInt8((rgbLight.redComponent * 255).rounded().clamped(0, 255)),
            letterbox_light_g: UInt8((rgbLight.greenComponent * 255).rounded().clamped(0, 255)),
            letterbox_light_b: UInt8((rgbLight.blueComponent * 255).rounded().clamped(0, 255)),
            panel_opacity: UInt8(panelOpacity.rounded()),
            model_color_r: UInt8((rgbModel.redComponent * 255).rounded().clamped(0, 255)),
            model_color_g: UInt8((rgbModel.greenComponent * 255).rounded().clamped(0, 255)),
            model_color_b: UInt8((rgbModel.blueComponent * 255).rounded().clamped(0, 255)),
            model_cut_color_r: UInt8((rgbCut.redComponent * 255).rounded().clamped(0, 255)),
            model_cut_color_g: UInt8((rgbCut.greenComponent * 255).rounded().clamped(0, 255)),
            model_cut_color_b: UInt8((rgbCut.blueComponent * 255).rounded().clamped(0, 255)),
            model_spin_rpm: Float(modelSpinRpm.clamped(0.25, 20)),
            startup_mode: UInt8(startupMode),
            esc_fullscreen: UInt8(escFullscreen),
            copy_photo: UInt8(copyPhoto),
            library_downloads: UInt8(libraryDownloads),
            passing_date: UInt8(passingDate),
            slideshow_interval_secs: slideshowInterval,
            deinterlace: deinterlace,
            movie_night_mode: movieNightMode,
            sound_picture: UInt8(soundPicture),
            continuous_episodes: continuousEpisodes,
            slideshow_motion: slideshowMotion,
            cursor_auto_hide: UInt8(cursorAutoHide),
            picker_fixed: pickerFixed,
            picker_dir: RustString(pickerDir),
            mute_live_audio: muteLiveAudio,
            describe_backend: UInt8(describeBackend),
            describe_endpoint: RustString(describeEndpoint),
            describe_model: RustString(describeModel),
            describe_prompt: RustString(describePrompt),
            describe_max_tokens: describeMaxTokens,
            describe_auto: describeAuto,
            speak_descriptions: speakDescriptions
        )
    }
}

extension Double {
    fileprivate func clamped(_ lo: Double, _ hi: Double) -> Double {
        Swift.min(Swift.max(self, lo), hi)
    }
}

/// **Settings ▸ Quick Sort** (task #136) — the destination folder behind each of the sixteen
/// one-key filing slots.
///
/// Its own pane rather than a section at the foot of General: sixteen folder rows is a screen's
/// worth of content, and burying it would make a feature you configure once and use for hours
/// look like an afterthought.
///
/// Auto-saving like every other pane — each edit pushes straight through
/// `quickSortSetSlot`, and the core diffs and no-ops when nothing changed, so the load echo
/// costs no disk write.
struct QuickSortPane: View {
    let model: CoreModel

    @State private var slots: [CoreModel.QuickSortSlotItem] = []
    /// Two-step Clear All. A confirmation dialog for a config reset would be heavier than the
    /// thing it guards, but sixteen configured folders is real work to lose to a stray click.
    @State private var confirmingClear = false
    /// Debounce for name typing — see `scheduleLabelPush`.
    @State private var labelPushTask: Task<Void, Never>?

    var body: some View {
        Form {
            Section {
                // Two Texts, not one wrapped paragraph: they say different things — what the
                // keys do, and what comes along for the ride — and letting the second sentence
                // start wherever the first happened to run out reads as one run-on blur.
                VStack(alignment: .leading, spacing: 3) {
                    Text("Press a slot's key while viewing a photo to file it into that folder.")
                    Text(
                        "Sidecar files (.xmp, .txt, .json) come along, and Undo puts "
                            + "everything back.")
                }
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            }
            Section("Slots") {
                ForEach($slots) { $slot in
                    row($slot)
                }
            }
            Section {
                if confirmingClear {
                    HStack {
                        Text("Clear all \(slots.count) destinations?")
                            .foregroundStyle(.secondary)
                        Spacer()
                        Button("Cancel") { confirmingClear = false }
                        Button("Clear All", role: .destructive) {
                            model.quickSortClearAll()
                            confirmingClear = false
                            reload()
                        }
                    }
                } else {
                    Button("Clear All Destinations…") { confirmingClear = true }
                        .frame(maxWidth: .infinity, alignment: .center)
                }
            } footer: {
                // Says the true thing rather than the reassuring one: the folders you choose
                // are saved, nothing about what you sorted ever is.
                Text(
                    "Blaze Viewer never records which photos you filed or where. "
                        + "Clearing removes the saved folder names too."
                )
                .font(.caption)
                .foregroundStyle(.tertiary)
            }
        }
        .formStyle(.grouped)
        .onAppear { reload() }
        // A folder got its key from the Folders panel. What's typed here is about the folder before.
        .onChange(of: model.folderKeyNews) {
            labelPushTask?.cancel()
            reload()
        }
    }

    /// One slot, on **two lines**: the identity (chord, name, mode) on top, the destination
    /// underneath.
    ///
    /// A single line does not fit. The Settings window is a fixed 560 pt and cannot be
    /// resized (that was punted after five attempts), while a destination path is arbitrarily
    /// long — so on one line the path column is squeezed to a stub like `/Users/j…nknown`,
    /// which is exactly the part you need to read to know the slot is pointed where you think.
    /// Giving the path its own full-width line is what buys it back.
    @ViewBuilder
    private func row(_ slot: Binding<CoreModel.QuickSortSlotItem>) -> some View {
        let s = slot.wrappedValue
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 8) {
                // The chord is the row's identity — it is what the fingers actually learn — so
                // it leads, in a fixed-width column so sixteen rows line up.
                Text(s.chord.isEmpty ? "—" : s.chord)
                    .font(.system(.body, design: .rounded).weight(.medium))
                    .foregroundStyle(s.chord.isEmpty ? .tertiary : .primary)
                    .frame(width: 34, alignment: .leading)
                // The name the sort pill will show. `prompt`, not the title argument: a
                // `TextField("x", text:)` in a macOS Form renders "x" as a LABEL to the left
                // of the box, which read as a mystery caption beside an unexplained empty
                // field. As a prompt it sits *inside* the box, greyed — so an untouched slot
                // literally shows the folder name it is going to fall back to.
                TextField(
                    "",
                    text: slot.label,
                    prompt: Text(s.folder.isEmpty ? "Slot \(s.index + 1)" : folderName(s.folder))
                )
                .labelsHidden()
                .textFieldStyle(.roundedBorder)
                .frame(maxWidth: .infinity)
                // Sixteen fields and sixteen menus alike: a screen reader has to hear which slot each belongs to.
                .accessibilityLabel("Slot \(s.index + 1) name")
                .onChange(of: s.label) { _, _ in scheduleLabelPush(slot.wrappedValue) }
                .onSubmit { push(slot.wrappedValue) }
                // Move vs Copy. A Copy leaves the photo in the deck, so the viewer does not
                // advance — worth knowing, hence the help tag rather than a bare label.
                Picker("", selection: slot.copies) {
                    Text("Move").tag(false)
                    Text("Copy").tag(true)
                }
                .labelsHidden()
                .frame(width: 92)
                .accessibilityLabel("Slot \(s.index + 1), move or copy")
                .help(
                    "Move takes the file out of its folder and advances to the next photo. "
                        + "Copy leaves the original in place, so the photo stays on screen.")
                .onChange(of: s.copies) { _, _ in push(slot.wrappedValue) }
            }
            HStack(spacing: 8) {
                // Indented to the name column so the path reads as belonging to the row above
                // rather than starting a new one.
                Spacer().frame(width: 34)
                Text(s.folder.isEmpty ? "No folder chosen" : s.folder)
                    .font(.caption)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .foregroundStyle(s.folder.isEmpty ? .tertiary : .secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .help(s.folder)
                Button("Choose…") { choose(slot) }
                    .controlSize(.small)
                if !s.folder.isEmpty {
                    Button {
                        slot.wrappedValue.folder = ""
                        slot.wrappedValue.label = ""
                        push(slot.wrappedValue)
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                    }
                    .buttonStyle(.borderless)
                    .foregroundStyle(.tertiary)
                    .help("Clear this slot")
                }
            }
        }
        .padding(.vertical, 2)
    }

    /// Push a name edit on a 250 ms debounce — the same shape as the main pane's
    /// `scheduleApply`, so typing a label doesn't rewrite `settings.toml` once per keystroke.
    private func scheduleLabelPush(_ slot: CoreModel.QuickSortSlotItem) {
        labelPushTask?.cancel()
        labelPushTask = Task {
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled else { return }
            push(slot)
        }
    }

    private func folderName(_ path: String) -> String {
        (path as NSString).lastPathComponent
    }

    private func choose(_ slot: Binding<CoreModel.QuickSortSlotItem>) {
        let panel = NSOpenPanel()
        defer { CoreModel.forgetPanelFolderMemory() }
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Choose"
        if panel.runModal() == .OK, let url = panel.url {
            slot.wrappedValue.folder = url.path
            push(slot.wrappedValue)
        }
    }

    private func push(_ slot: CoreModel.QuickSortSlotItem) {
        model.quickSortSetSlot(slot)
    }

    private func reload() {
        slots = model.quickSortSlots()
    }
}
