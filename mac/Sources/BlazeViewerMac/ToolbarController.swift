import AppKit
import BlazeMacFfi

/// The window toolbar (task #55) — the mouse-driven discoverability layer over the
/// keyboard-first core. AppKit sibling of `MenuBar.swift`: every control fires a stable
/// Action id through `CoreModel.menuAction(_:)` (the same path a keypress/menu item uses),
/// and `sync(...)` mirrors the live `MenuState` onto it.
///
/// **Rendering.** Momentary/selection clusters (nav, random, rotate, zoom, scale) are native
/// `NSToolbarItemGroup`s — the system draws them as glass capsules, correctly sized, no focus
/// ring. The **toggles** (Folders / Info / Inspector / Slideshow) are `pushOnPushOff` buttons
/// so their `.on` state shows the accent-tinted background macOS uses for active toolbar
/// controls (a plain toolbar item has no on-state). Slideshow additionally carries the live
/// interval text ("4s"), so it's a custom view either way.
///
/// **Overflow priority.** When the window is too narrow AppKit collapses items into the `»`
/// menu, lowest `visibilityPriority` first. The tiers encode the owner's essential-vs-rare
/// intuition: nav + info never drop (`.high`); rotate + fullscreen drop first (`.low`); power
/// features (save, pin, compare, copy, reveal, delete, describe, open, settings, parent) live
/// only in the Customize palette.
@MainActor
final class ToolbarController: NSObject, NSToolbarDelegate {
    private weak var model: CoreModel?

    /// The toolbar we own — re-asserted onto the window if SwiftUI swaps its own in.
    let toolbar: NSToolbar

    /// Item identifier → its Action id, for click dispatch. Identifier-keyed (not instance-
    /// keyed), so it's safe against the palette copies `willBeInsertedIntoToolbar: false`
    /// spawns. `sync` reaches live state by walking `toolbar.items` — never a cached instance,
    /// because opening Customize builds duplicate item/button instances and a cached reference
    /// would point at the wrong (palette/stale) one (the "slideshow time freezes in Customize"
    /// bug).
    private var actionForItem: [NSToolbarItem.Identifier: String] = [:]

    /// SF Symbols at a fixed moderate size — the toolbar-standard weight. Applied to every
    /// glyph via `symbol(_:)`. (v2 used `.large` scale, which made wide glyphs like `shuffle`
    /// look oversized next to thin chevrons; a fixed point size evens them out.)
    private static let symbolConfig = NSImage.SymbolConfiguration(pointSize: 15, weight: .regular)

    init(model: CoreModel?) {
        self.model = model
        self.toolbar = NSToolbar(identifier: "BlazeViewerToolbar")
        super.init()
        toolbar.delegate = self
        toolbar.allowsUserCustomization = true // the Customize sheet (drag items in/out)
        toolbar.autosavesConfiguration = true // remembers the user's set + Hide Toolbar choice
        toolbar.displayMode = .iconOnly
    }

    /// Attach to the window. `.unified` is the taller, more visible bar; the window title +
    /// "N of M" subtitle sit leading (`CoreModel.applyWindowTitle`), the centered nav cluster
    /// follows.
    func install(on window: NSWindow) {
        if toolbar.items.isEmpty { makeItems() }
        window.toolbar = toolbar
        // A hidden toolbar's items are asked for only when somebody looks at them, so that's now.
        _ = toolbar.items
        ready = [:]
        window.toolbarStyle = .unified
    }

    /// How far from the window's right edge the middle between Browse's button and the next one is. That's the same for every width of the window, as the title
    /// takes the room that's left.
    func gapAfterBrowse() -> Gap {
        guard browseHasNeighbor else { return .none }
        guard toolbar.isVisible, let shown = toolbar.visibleItems,
            let at = shown.firstIndex(where: { $0.itemIdentifier == .browse }), let button = shown[at].view, let window = button.window,
            let next = shown[(at + 1)...].first(where: { ![NSToolbarItem.Identifier.space, .flexibleSpace].contains($0.itemIdentifier) })
        else { return .unknown }
        // The Folder buttons are a group that doesn't say where it is.
        guard let view = next.view, view.window === window else { return .none }
        let (ends, begins) = (button.convert(button.bounds, to: nil).maxX, view.convert(view.bounds, to: nil).minX)
        return Self.gap(from: ends, to: begins, in: window.frame.width, afterTitle: shown[..<at].allSatisfy { [.space, .flexibleSpace].contains($0.itemIdentifier) })
    }

    /// Between a button that ends here and one that begins there.
    ///
    /// `afterTitle`: it's the first button, so the title takes all the room before it. If the next one is far away all the same, macOS has laid the toolbar out without the title.
    /// It does that for a few frames while a window or the divider is dragged, and back again. Taken for a toolbar without a gap, it gave Browse its usual width for just that
    /// long: the divider jumped by a hundred points and the thumbnails went from one column to two and back, many times a second (the owner's recording of 2026-12-31). So that
    /// says nothing, and what was measured before holds.
    static func gap(from ends: CGFloat, to begins: CGFloat, in width: CGFloat, afterTitle: Bool) -> Gap {
        // Some have a little room of their own around what's drawn, and two of those overlap.
        guard ends > 0, begins - ends > -10 else { return .none }
        guard begins - ends < 60 else { return afterTitle ? .unknown : .none }
        return .at(width - (ends + begins) / 2)
    }

    /// `none`: the buttons are arranged so that there isn't one to go by. `unknown`: it can't be measured now, as with a hidden toolbar, or with the button behind the »
    /// of a very small window.
    enum Gap: Equatable { case at(CGFloat), none, unknown }

    /// Whether there's such a gap at all, the way somebody has arranged the buttons (View > Customize Toolbar): Browse's is there, and another one comes after it.
    private var browseHasNeighbor: Bool {
        let ids = toolbar.items.map(\.itemIdentifier).filter { ![.space, .flexibleSpace].contains($0) }
        return ids.firstIndex(of: .browse).map { $0 + 1 < ids.count } ?? false
    }

    /// Items that are finished before the toolbar goes on the window.
    private var ready: [NSToolbarItem.Identifier: NSToolbarItem] = [:]
    /// How many had to be made while it did.
    private(set) var madeLate = 0

    /// Called a moment after items were added or taken out, for the model to tell the toolbar the state again (`sync`).
    var itemsChanged: () -> Void = {}
    private var itemsChangedIsDue = false

    /// An item comes as it was made: Slideshow says "4s" whatever the interval is, and Play Animation looks ready on a
    /// still. `sync` only reaches items that are in the toolbar, and the model only syncs when something changes, so
    /// one dragged in from the Customize sheet stayed that way until then. The item isn't among the toolbar's yet
    /// when this is called, hence the next turn of the main queue. Once for however many come together.
    func toolbarWillAddItem(_ notification: Notification) { someChanged() }
    func toolbarDidRemoveItem(_ notification: Notification) { someChanged() }

    private func someChanged() {
        guard !itemsChangedIsDue else { return }
        itemsChangedIsDue = true
        DispatchQueue.main.async { [weak self] in
            self?.itemsChangedIsDue = false
            self?.itemsChanged()
        }
    }

    /// AppKit asks for the items one by one while the toolbar goes on. Making a group measures its buttons, and that lets
    /// SwiftUI catch up on an update of the window it still owes. That update asks for all items too, in the middle of it,
    /// and AppKit aborts: "index < [_currentItems count]". It hit the first start on a new Mac
    /// (macOS 27, 2026-12-28). With finished items there's nothing to measure then.
    private func makeItems() {
        // As the user has arranged them, where AppKit keeps that.
        let saved = UserDefaults.standard.dictionary(forKey: "NSToolbar Configuration \(toolbar.identifier)")
        let ids = Self.toMake(saved, defaults: toolbarDefaultItemIdentifiers(toolbar))
        madeLate = 0
        for id in ids where ready[id] == nil { ready[id] = make(id) }
    }

    /// The items AppKit will ask for, going by the toolbar it has saved. One that has joined the default ones since then it puts
    /// in as well, wherever somebody has arranged the others (tried on macOS 27.2, 2026-12-29).
    static func toMake(_ saved: [String: Any]?, defaults: [NSToolbarItem.Identifier]) -> [NSToolbarItem.Identifier] {
        guard let theirs = saved?["TB Item Identifiers"] as? [String] else { return defaults }
        let known = Set(saved?["TB Default Item Identifiers"] as? [String] ?? [])
        return theirs.map { NSToolbarItem.Identifier($0) } + defaults.filter { !known.contains($0.rawValue) }
    }

    /// Heal a SwiftUI clobber (identity check preserves the user's Hide-Toolbar choice, which
    /// keeps *our* object, just hidden). Skipped in the borderless speed mode (no titlebar).
    func reassertIfClobbered(on window: NSWindow, speedMode: Bool) {
        guard !speedMode else { return }
        if window.toolbar !== toolbar {
            install(on: window)
        }
    }

    // MARK: - Live state (menu-bar parity)

    /// Mirror the live state onto whatever items are **currently in the toolbar** (walking
    /// `toolbar.items`, not a cache): the selected scale segment, the toggle on-states (accent
    /// background), the slideshow glyph + interval, and the palette items' context enables.
    /// `treeVisible` and `slideshowInterval` live outside `MenuState`, so `CoreModel` passes
    /// them in.
    func sync(
        _ s: MenuStateFfi, treeVisible: Bool, slideshowInterval: String,
        hasMotion: Bool, playing: Bool
    ) {
        let toggleState = { (item: NSToolbarItem, on: Bool) in
            (item.view as? NSButton)?.state = on ? .on : .off
        }
        for item in toolbar.items {
            switch item.itemIdentifier {
            case .navigation, .random:
                refreshTips(item.view as? HoldSegmentedControl)
            case .scale:
                (item as? NSToolbarItemGroup)?.selectedIndex = Int(s.scale)
            case .browse:
                toggleState(item, model?.browse.state.visible == true)
                if let tip = model?.toolbarTip("Browse", "browse"), item.toolTip != tip { item.toolTip = tip }
            case .folderTree:
                toggleState(item, treeVisible)
            case .reveal:
                // Greyed out as in the File menu. A second `case .reveal` further down did this and was never
                // reached: a switch takes the first case that fits.
                item.isEnabled = s.reveal_enabled
                if let title = model?.revealTitle, item.label != title {
                    (item.label, item.toolTip) = (title, title)
                }
            case .infoLine:
                toggleState(item, s.info_basic)
            case .inspector:
                toggleState(item, s.info_full)
            case .playAnimation:
                if let b = item.view as? NSButton {
                    b.isEnabled = hasMotion // dim on a still
                    b.state = playing ? .on : .off // light up while playing
                }
            case .slideshow:
                (item.view as? SlideshowButton)?.sync(
                    running: s.slideshow, title: "  \(slideshowInterval)", fill: slideFill)
                // The two keys in it are called by what they print, and somebody may have given them others.
                if let tip = model?.slideshowTip, item.toolTip != tip { item.toolTip = tip }
            case .rotate:
                item.isEnabled = model?.textVisible != true
            case .saveRotation:
                item.isEnabled = s.save_rotation_enabled
            case .compare:
                item.isEnabled = s.compare_toggle_enabled
            case .pin:
                item.isEnabled = s.compare_pin_enabled
            case .delete:
                let library = model?.canChangeLibrary == true
                item.isEnabled = s.file_actions_enabled || library
                if let title = model?.deleteTitle, item.label != title {
                    (item.label, item.toolTip) = (title, title)
                }
            default:
                break
            }
        }
    }

    /// How far the slide on screen is, for as long as that's worth showing.
    private var slideFill: SlideshowButton.Fill?

    /// `part` below 0: nothing to show.
    func slideProgress(part: Double, left: Double) {
        slideFill = part < 0 ? nil : .init(part: part, left: left)
        for case let b as SlideshowButton in toolbar.items.map(\.view) {
            b.sync(running: b.isRunning, title: b.title, fill: slideFill)
        }
    }

    /// Previous / Next / Random name their keys, which the Shortcuts editor can change.
    private func refreshTips(_ seg: HoldSegmentedControl?) {
        guard let seg, let model else { return }
        for (i, segment) in seg.names.enumerated() {
            let tip = model.toolbarTip(segment.name, segment.id)
            if seg.toolTip(forSegment: i) != tip { seg.setToolTip(tip, forSegment: i) }
        }
    }

    // MARK: - Firing

    @objc private func itemFired(_ sender: NSToolbarItem) {
        guard let id = actionForItem[sender.itemIdentifier] else { return }
        model?.toolbarAction(id)
    }

    /// Toggle buttons + slideshow carry their Action id on the button's `identifier` (the
    /// sender is the `NSButton`, not the toolbar item). The `pushOnPushOff` flip is cosmetic;
    /// the core owns the real toggle and the next `sync` sets the authoritative state.
    @objc private func toggleFired(_ sender: NSButton) {
        guard let id = sender.identifier?.rawValue else { return }
        if id == "browse" { model?.browse.toggle() } else { model?.toolbarAction(id) }
    }

    // Group actions fire with the group as sender; `selectedIndex` is the clicked segment.
    // (nav + random are hold-capable instead — see `holdNav` / `HoldSegmentedControl` — so
    // press-and-hold blazes; the other groups stay plain click.)
    @objc private func folderNavFired(_ g: NSToolbarItemGroup) {
        model?.toolbarAction(g.selectedIndex == 0 ? "prev_folder" : "next_folder")
    }

    @objc private func rotateFired(_ g: NSToolbarItemGroup) {
        model?.toolbarAction(g.selectedIndex == 0 ? "rotate_ccw" : "rotate_cw")
    }

    @objc private func zoomFired(_ g: NSToolbarItemGroup) {
        model?.toolbarAction(g.selectedIndex == 0 ? "zoom_out" : "zoom_in")
    }

    @objc private func scaleFired(_ g: NSToolbarItemGroup) {
        switch g.selectedIndex {
        case 0: model?.toolbarAction("scale_fit")
        case 1: model?.toolbarAction("scale_fill")
        default: model?.toolbarAction("scale_original")
        }
    }

    // MARK: - NSToolbarDelegate

    /// The default set: a leading gap centers the "moving through photos" cluster (nav ·
    /// random · folder-nav · slideshow) off the title; the rotate pair + panel toggles trail,
    /// and Fullscreen sits on its own past a fixed space (not clustered with the panels).
    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        // Browse opens at the left edge, so its button is there. A trial (task #260).
        (BrowseModel.isOn ? [.browse] : []) + [
            .flexibleSpace,
            .navigation, .random, .folderNav, .slideshow, .playAnimation,
            .flexibleSpace,
            .rotate, .folderTree, .infoLine, .inspector,
            .space, .fullscreen,
        ]
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        (BrowseModel.isOn ? [.browse] : []) + [
            .navigation, .random, .folderNav, .slideshow, .scale, .rotate, .saveRotation, .zoom,
            .folderTree, .infoLine, .inspector, .fullscreen, .playAnimation, .compare, .pin,
            .copy, .copyPath, .reveal, .delete, .describe, .showText,
            .openFile, .openFolder, .settings, .openParent,
            .space, .flexibleSpace,
        ]
    }

    func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier id: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        // The Customize sheet's copies are always new ones.
        if flag, let item = ready.removeValue(forKey: id) { return item }
        madeLate += 1
        return make(id)
    }

    private func make(_ id: NSToolbarItem.Identifier) -> NSToolbarItem? {
        switch id {
        case .navigation:
            // Hold-capable (task #55): press-and-hold blazes like holding Space (the core's
            // pointer-nav hold-to-blaze); a quick click is a single advance.
            return holdNav(id, images: [symbol("chevron.left"), symbol("chevron.right")],
                           actionIds: ["prev", "next"], tips: ["Previous", "Next"],
                           menu: ["Previous", "Next"], says: ["Previous Photo", "Next Photo"],
                           priority: .high, palette: "Navigate")
        case .random:
            // Hold-capable too (holding blazes through the random walk). No mirrored-shuffle
            // glyph exists in SF Symbols — flip `shuffle` horizontally for the "previous
            // random" segment. BOTH segments go through the same draw pipeline: mixing a raw
            // symbol image (which the segmented control scales up, → oversized) with a
            // hand-drawn one (left at natural size, → smaller) made the pair huge AND
            // mismatched. Same pipeline → same size.
            return holdNav(id, images: [shuffleImage(flipped: true), shuffleImage(flipped: false)],
                           actionIds: ["random_prev", "random"],
                           tips: ["Previous random", "Random"],
                           menu: ["Previous Random", "Random"], says: ["Previous Random", "Random"],
                           palette: "Random")
        case .folderNav:
            // Previous / next FOLDER (the sibling-folder jump, `Alt+←`/`Alt+→`). Double
            // chevrons distinguish it from the single-chevron photo nav ("jump a whole group").
            // Labels stay SHORT ("Folder"/"Folder") for the same reason as .random — segment
            // width tracks the label even in `.iconOnly`; the tooltips carry the direction.
            return group(id, images: [symbol("chevron.left.2"), symbol("chevron.right.2")],
                         labels: ["Folder", "Folder"],
                         tips: ["Previous folder", "Next folder"], says: ["Previous Folder", "Next Folder"],
                         mode: .momentary, action: #selector(folderNavFired(_:)), palette: "Folder Navigation")
        case .rotate:
            return group(id, images: [symbol("rotate.left"), symbol("rotate.right")],
                         labels: ["Rotate Left", "Rotate Right"],
                         tips: ["Rotate left", "Rotate right"],
                         mode: .momentary, action: #selector(rotateFired(_:)), priority: .low,
                         palette: "Rotate")
        case .zoom:
            return group(id, images: [symbol("minus.magnifyingglass"), symbol("plus.magnifyingglass")],
                         labels: ["Zoom Out", "Zoom In"], tips: ["Zoom out", "Zoom in"],
                         mode: .momentary, action: #selector(zoomFired(_:)), palette: "Zoom")
        case .scale:
            return titleGroup(id, titles: ["Fit", "Fill", "1:1"],
                              labels: ["Fit", "Crop to Fill", "Actual Size"],
                              tips: ["Fit to window", "Crop to fill", "Actual size (1:1)"],
                              action: #selector(scaleFired(_:)), palette: "Scale")

        case .slideshow:
            return slideshowControl(id)
        case .browse:
            // Not `sidebar.left`: Browse has a sidebar of its own now, which View > Hide Sidebar is about (the owner,
            // 2026-12-29).
            let item = toggle(id, action: "browse", symbol: BrowseModel.symbol, label: "Browse", priority: .high)
            item.toolTip = model?.toolbarTip("Browse", "browse") ?? "Browse"
            return item
        case .folderTree:
            return toggle(id, action: "folder_tree", symbol: "folder.circle", label: "Folders")
        case .infoLine:
            return toggle(id, action: "info", symbol: "info", label: "Image Info")
        case .inspector:
            return toggle(id, action: "full_exif", symbol: "info.circle", label: "Details",
                          priority: .high)

        case .fullscreen:
            // `.high`: Fullscreen is one of the most-used controls, so it should be among the
            // LAST items shed into the `»` overflow when the window narrows — never the first.
            // (AppKit still parks the `»` chevron to its right; a titlebar accessory could put
            // it to the left like Preview's search, but an accessory doesn't get the toolbar's
            // Liquid Glass, so the button looked bare — the glass look wins here.)
            return button(id, action: "fullscreen",
                          symbol: "arrow.up.left.and.arrow.down.right", label: "Quick Full Screen",
                          priority: .high)
        case .saveRotation:
            return button(id, action: "save_rotation", symbol: "square.and.arrow.down",
                          label: "Save Rotation")
        case .playAnimation:
            // A toggle so it lights (accent background) while playing; `sync` also dims it
            // (disabled) when the current image has no motion.
            return toggle(id, action: "play_pause", symbol: "livephoto.play", label: "Play Animation")
        case .compare:
            return button(id, action: "compare_toggle", symbol: "rectangle.on.rectangle",
                          label: "Compare")
        case .pin:
            return button(id, action: "compare_pin", symbol: "pin", label: "Pin")
        case .copy:
            return button(id, action: "copy", symbol: "doc.on.doc", label: "Copy")
        case .copyPath:
            return button(id, action: "copy_path", symbol: "doc.on.clipboard", label: "Copy Path")
        case .reveal:
            return button(id, action: "reveal", symbol: "folder", label: "Show in Finder")
        case .delete:
            return button(id, action: "delete", symbol: "trash", label: "Delete")
        case .describe:
            return button(id, action: "describe", symbol: "sparkles", label: "Describe")
        case .showText:
            return button(id, action: "show_text", symbol: "text.viewfinder", label: "Text")
        case .openFile:
            return button(id, action: "open_file", symbol: "doc", label: "Open File")
        case .openFolder:
            return button(id, action: "open_folder", symbol: "folder.badge.plus", label: "Open Folder")
        case .settings:
            return button(id, action: "settings", symbol: "gearshape", label: "Settings")
        case .openParent:
            return button(id, action: "open_parent", symbol: "arrow.up", label: "Enclosing Folder")
        default:
            return nil
        }
    }

    // MARK: - Builders

    /// A native image group (one glass segmented capsule). `tips` set **per-segment** tooltips
    /// — a group-level `toolTip` would show for every segment, which reads wrong.
    ///
    /// `says`: what a screen reader calls each segment, where the labels don't say it ("Folder", "Folder"). A segment takes its name from its
    /// image, and a symbol without one is called by its own name ("Forward" for a chevron) or nothing at all.
    private func group(
        _ id: NSToolbarItem.Identifier, images: [NSImage], labels: [String], tips: [String], says: [String]? = nil,
        mode: NSToolbarItemGroup.SelectionMode, action: Selector,
        priority: NSToolbarItem.VisibilityPriority = .standard, palette: String
    ) -> NSToolbarItemGroup {
        for (image, name) in zip(images, says ?? labels) { image.accessibilityDescription = name }
        let g = NSToolbarItemGroup(itemIdentifier: id, images: images, selectionMode: mode,
                                   labels: labels, target: self, action: action)
        g.visibilityPriority = priority
        // Always render the segmented capsule; never let AppKit collapse it into a pull-down
        // popup when the window narrows (`.automatic` does — a useless dropdown-of-buttons for a
        // momentary pair). `.expanded` keeps the buttons; when there's truly no room the whole
        // group drops into the `»` overflow instead.
        g.controlRepresentation = .expanded
        g.label = palette
        g.paletteLabel = palette
        for (i, tip) in tips.enumerated() where i < g.subitems.count {
            g.subitems[i].toolTip = tip
        }
        return g
    }

    /// A hold-capable segmented pair (nav / random) — the one place we can't use a native
    /// `NSToolbarItemGroup`, because a group only reports clicks, never press-and-hold. A
    /// `HoldSegmentedControl` (subclass) hosted in a view-based item gives us mouse down/up →
    /// `beginPointerNav`/`endPointerNav`, so holding blazes. `actionIds[i]` is the Action id
    /// for segment `i` (0 = left/previous, 1 = right/next). We rely on Tahoe styling the
    /// standalone control with Liquid Glass to match the native groups (owner-verified).
    ///
    /// `menu` names the two commands as the Go menu does, for the toolbar's » menu. A view can't be shown there, and
    /// this one takes the mouse itself, so without that the item sat in the menu under its name and did nothing.
    ///
    /// `says` names the two segments for a screen reader, which otherwise hears the symbol's own name ("Back", "Forward", as Browse's two buttons
    /// are called) or nothing for the drawn shuffle.
    private func holdNav(
        _ id: NSToolbarItem.Identifier, images: [NSImage], actionIds: [String], tips: [String],
        menu: [String], says: [String], priority: NSToolbarItem.VisibilityPriority = .standard, palette: String
    ) -> NSToolbarItem {
        let seg = HoldSegmentedControl()
        seg.segmentCount = images.count
        seg.trackingMode = .momentary
        seg.focusRingType = .none
        for (i, img) in images.enumerated() {
            img.accessibilityDescription = says[i]
            seg.setImage(img, forSegment: i)
        }
        seg.names = Array(zip(tips, actionIds)).map { (name: $0, id: $1) }
        refreshTips(seg)
        seg.onPress = { [weak self] idx in
            guard idx >= 0, idx < actionIds.count else { return }
            self?.model?.beginPointerNav(actionIds[idx])
        }
        seg.onRelease = { [weak self] in self?.model?.endPointerNav() }
        let item = NSToolbarItem(itemIdentifier: id)
        item.view = seg
        item.label = palette
        item.paletteLabel = palette
        item.visibilityPriority = priority
        let overflow = NSMenuItem(title: palette, action: nil, keyEquivalent: "")
        let commands = NSMenu(title: palette)
        for (title, action) in zip(menu, actionIds) {
            let entry = NSMenuItem(title: title, action: #selector(overflowFired(_:)), keyEquivalent: "")
            entry.target = self
            entry.representedObject = action
            commands.addItem(entry)
        }
        overflow.submenu = commands
        item.menuFormRepresentation = overflow
        return item
    }

    /// One step, as from the Go menu. Holding is for the buttons.
    @objc private func overflowFired(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String else { return }
        model?.toolbarAction(id)
    }

    /// A native title group (text segments — Fit/Fill/1:1).
    private func titleGroup(
        _ id: NSToolbarItem.Identifier, titles: [String], labels: [String], tips: [String],
        action: Selector, palette: String
    ) -> NSToolbarItemGroup {
        let g = NSToolbarItemGroup(itemIdentifier: id, titles: titles, selectionMode: .selectOne,
                                   labels: labels, target: self, action: action)
        g.controlRepresentation = .expanded // stay segmented; don't collapse to a pull-down
        g.label = palette
        g.paletteLabel = palette
        for (i, tip) in tips.enumerated() where i < g.subitems.count {
            g.subitems[i].toolTip = tip
        }
        return g
    }

    /// A plain bordered action button (glass) — native customization, explicit enable control.
    private func button(
        _ id: NSToolbarItem.Identifier, action: String, symbol name: String, label: String,
        priority: NSToolbarItem.VisibilityPriority = .standard
    ) -> NSToolbarItem {
        let item = NSToolbarItem(itemIdentifier: id)
        item.image = symbol(name)
        item.label = label
        item.paletteLabel = label
        item.toolTip = label
        item.target = self
        item.action = #selector(itemFired(_:))
        item.isBordered = true
        item.autovalidates = false
        item.visibilityPriority = priority
        actionForItem[id] = action
        return item
    }

    /// A toggle: a `pushOnPushOff` button whose `.on` state shows the accent-tinted background
    /// macOS uses for active toolbar controls (`sync` drives the state). View-based (the only
    /// way to get the on-state), sized to fit, focus ring off.
    private func toggle(
        _ id: NSToolbarItem.Identifier, action: String, symbol name: String, label: String,
        priority: NSToolbarItem.VisibilityPriority = .standard
    ) -> NSToolbarItem {
        let b = NSButton(image: symbol(name), target: self, action: #selector(toggleFired(_:)))
        b.setButtonType(.pushOnPushOff)
        b.bezelStyle = .texturedRounded
        b.imagePosition = .imageOnly
        b.focusRingType = .none
        b.identifier = NSUserInterfaceItemIdentifier(action)
        // Intrinsic sizing (the system measures the button) — the modern replacement for the
        // deprecated item.minSize/maxSize.
        let item = NSToolbarItem(itemIdentifier: id)
        item.view = b
        item.label = label
        item.paletteLabel = label
        item.toolTip = label
        item.visibilityPriority = priority
        return item
    }

    /// The slideshow control: a `pushOnPushOff` button (accent background while running) that
    /// also shows the live interval. Fixed width so the button doesn't jiggle as the interval
    /// changes with `[` / `]`. The one custom view (no native item shows a live value).
    private func slideshowControl(_ id: NSToolbarItem.Identifier) -> NSToolbarItem {
        let b = SlideshowButton(title: "  4s", image: symbol("play.square.stack"), target: self,
                                action: #selector(toggleFired(_:)))
        b.setButtonType(.pushOnPushOff)
        b.bezelStyle = .texturedRounded
        b.imagePosition = .imageLeading
        b.focusRingType = .none
        b.identifier = NSUserInterfaceItemIdentifier("slideshow")
        // A fixed width (sized for the widest interval, "60.0s") so adjusting `[`/`]` doesn't
        // resize the button. A width constraint is the modern replacement for item.minSize/
        // maxSize; height stays intrinsic.
        b.translatesAutoresizingMaskIntoConstraints = false
        b.widthAnchor.constraint(equalToConstant: 78).isActive = true
        let item = NSToolbarItem(itemIdentifier: id)
        item.view = b
        item.label = "Slideshow"
        item.paletteLabel = "Slideshow"
        item.toolTip = model?.slideshowTip ?? "Start / stop slideshow"
        return item
    }

    /// An SF Symbol as a template toolbar image at the shared size.
    private func symbol(_ name: String) -> NSImage {
        (NSImage(systemSymbolName: name, accessibilityDescription: nil)?
            .withSymbolConfiguration(Self.symbolConfig)) ?? NSImage()
    }

    /// The `shuffle` glyph, optionally horizontally flipped, drawn into a layout-neutral
    /// template image. Both random segments use this (see `.random`) so they're the same image
    /// *type* and therefore the same size — the fix for the oversized/mismatched pair. Kept
    /// template so it still tints with the theme/accent.
    private func shuffleImage(flipped: Bool) -> NSImage {
        let base = symbol("shuffle")
        let out = NSImage(size: base.size, flipped: false) { rect in
            guard let ctx = NSGraphicsContext.current?.cgContext else { return false }
            if flipped {
                ctx.translateBy(x: rect.width, y: 0)
                ctx.scaleBy(x: -1, y: 1)
            }
            base.draw(in: rect)
            return true
        }
        out.isTemplate = true
        return out
    }
}

// The toolbar-item vocabulary — one identifier per affordance (raw values are the autosave
// keys, so keep them stable).
extension NSToolbarItem.Identifier {
    static let navigation = NSToolbarItem.Identifier("pb.navigation")
    static let random = NSToolbarItem.Identifier("pb.random")
    static let folderNav = NSToolbarItem.Identifier("pb.folderNav")
    static let slideshow = NSToolbarItem.Identifier("pb.slideshow")
    static let scale = NSToolbarItem.Identifier("pb.scale")
    static let rotate = NSToolbarItem.Identifier("pb.rotate")
    static let saveRotation = NSToolbarItem.Identifier("pb.saveRotation")
    static let zoom = NSToolbarItem.Identifier("pb.zoom")
    static let browse = NSToolbarItem.Identifier("pb.browse")
    static let folderTree = NSToolbarItem.Identifier("pb.folderTree")
    static let infoLine = NSToolbarItem.Identifier("pb.infoLine")
    static let inspector = NSToolbarItem.Identifier("pb.inspector")
    static let fullscreen = NSToolbarItem.Identifier("pb.fullscreen")
    static let playAnimation = NSToolbarItem.Identifier("pb.playAnimation")
    static let compare = NSToolbarItem.Identifier("pb.compare")
    static let pin = NSToolbarItem.Identifier("pb.pin")
    static let copy = NSToolbarItem.Identifier("pb.copy")
    static let copyPath = NSToolbarItem.Identifier("pb.copyPath")
    static let reveal = NSToolbarItem.Identifier("pb.reveal")
    static let delete = NSToolbarItem.Identifier("pb.delete")
    static let describe = NSToolbarItem.Identifier("pb.describe")
    static let showText = NSToolbarItem.Identifier("pb.showText")
    static let openFile = NSToolbarItem.Identifier("pb.openFile")
    static let openFolder = NSToolbarItem.Identifier("pb.openFolder")
    static let settings = NSToolbarItem.Identifier("pb.settings")
    static let openParent = NSToolbarItem.Identifier("pb.openParent")
}

/// An `NSSegmentedControl` that reports press-and-**hold** per segment, for toolbar hold-to-blaze
/// (task #55). It deliberately bypasses the control's normal click action and modal tracking
/// loop: `mouseDown` begins the hold (and shows the pressed segment), `mouseUp` ends it — so a
/// quick press→release is one begin→end (a single advance, like a Space tap) and holding blazes.
/// Not calling `super.mouseDown` is the whole point: the default runs a nested tracking loop
/// that blocks until mouse-up and fires the normal action (a second, unwanted advance).
final class HoldSegmentedControl: NSSegmentedControl {
    /// Pressed-segment index (0 = left, 1 = right).
    var onPress: ((Int) -> Void)?
    /// Released (regardless of where the cursor ended up — the down-view gets the up).
    var onRelease: (() -> Void)?
    /// Each segment's name and Action id, for its tooltip.
    var names: [(name: String, id: String)] = []

    private var holding = false

    override func mouseDown(with event: NSEvent) {
        let x = convert(event.locationInWindow, from: nil).x
        let seg = segmentAt(x)
        holding = true
        setSelected(true, forSegment: seg) // pressed feedback for the duration of the hold
        onPress?(seg)
    }

    override func mouseUp(with event: NSEvent) { endHold() }

    private func endHold() {
        guard holding else { return }
        holding = false
        for i in 0..<segmentCount { setSelected(false, forSegment: i) }
        onRelease?()
    }

    /// Which segment a window-space `x` falls in. Equal-width division — our nav/random pairs
    /// are two like-sized segments, so it's exact enough; a boundary miss merely picks the
    /// neighbouring direction.
    private func segmentAt(_ x: CGFloat) -> Int {
        let w = bounds.width / CGFloat(max(1, segmentCount))
        return min(segmentCount - 1, max(0, Int(x / w)))
    }
}
