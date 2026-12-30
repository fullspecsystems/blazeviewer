import AppKit
import SwiftUI

/// The window for renaming many files (task #369). It holds nothing up: somebody looks at the files, plays one or deletes one while they choose the names
/// (the owner, 2026-12-29). It moves by itself and stays above the viewer. Other apps' windows may cover it, as they may cover any window.
@MainActor
final class RenamePanel: NSPanel, NSWindowDelegate {
    private static let remembered = "Rename"

    private let rename: RenameModel
    private weak var viewer: NSWindow?
    private var watching: [NSObjectProtocol] = []

    /// `remembers`: it comes back where somebody left it.
    init(rename: RenameModel, over viewer: NSWindow?, remembers: Bool = true) {
        (self.rename, self.viewer) = (rename, viewer)
        super.init(
            contentRect: NSRect(origin: .zero, size: RenameView.size), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: true)
        isReleasedWhenClosed = false
        hidesOnDeactivate = false // somebody may be copying names from another app
        isRestorable = false
        collectionBehavior = .fullScreenAuxiliary
        contentView = NSHostingView(
            rootView: RenameView(
                rename: rename,
                titled: { [weak self] title, place in
                    self?.title = title
                    self?.subtitle = place
                },
                changed: { [weak self] in
                    DispatchQueue.main.async { self?.enterNewField() }
                }))
        contentMinSize = RenameView.least
        delegate = self
        place(remembers: remembers)
        follow()
    }

    private func place(remembers: Bool) {
        let known = remembers && setFrameUsingName(Self.remembered)
        // On another display somebody would look for it.
        if !known || (viewer?.screen != nil && viewer?.screen != screen) {
            setFrame(Self.frame(frame.size, over: viewer?.frame, on: (viewer?.screen ?? NSScreen.main)?.visibleFrame), display: false)
        }
        if remembers { setFrameAutosaveName(Self.remembered) }
    }

    /// Over the middle of the viewer, and all of it on the screen.
    static func frame(_ size: CGSize, over viewer: NSRect?, on visible: NSRect?) -> NSRect {
        guard let visible else { return NSRect(origin: .zero, size: size) }
        let over = viewer ?? visible
        let size = CGSize(width: min(size.width, visible.width), height: min(size.height, visible.height))
        return NSRect(
            x: min(max(over.midX - size.width / 2, visible.minX), visible.maxX - size.width),
            y: min(max(over.midY - size.height / 2, visible.minY), visible.maxY - size.height), width: size.width, height: size.height)
    }

    /// Above the viewer, however somebody clicks on that. While Blaze is in front it floats, for only then does the window server itself keep it there: put
    /// back with every click, it was behind the viewer for up to 45 ms each time, and once it stayed there where nobody would find it (measured by Fabio,
    /// 2026-12-29). With another app in front it's a window like any other, right above the viewer, and that app's windows cover it.
    ///
    /// Not as the viewer's child window, which would be dragged along with it. It goes with the viewer, and out of the way of its questions.
    private func follow() {
        func on(_ name: Notification.Name, _ of: AnyObject?, _ what: @escaping @MainActor () -> Void) {
            watching.append(
                NotificationCenter.default.addObserver(forName: name, object: of, queue: nil) { _ in MainActor.assumeIsolated(what) })
        }
        on(NSApplication.didBecomeActiveNotification, NSApp) { [weak self] in self?.takePlace() }
        on(NSApplication.didResignActiveNotification, NSApp) { [weak self] in self?.takePlace(active: false) }
        takePlace()
        guard let viewer else { return }
        on(NSWindow.willBeginSheetNotification, viewer) { [weak self] in self?.takePlace(asking: true) }
        on(NSWindow.didEndSheetNotification, viewer) { [weak self] in self?.takePlace() }
        // Leaving the Mac's full screen put the viewer in front, and nobody could find this one (Fabio).
        for change in [NSWindow.didExitFullScreenNotification, NSWindow.didEnterFullScreenNotification] {
            on(change, viewer) { [weak self] in
                self?.takePlace()
                self?.orderFront(nil)
            }
        }
        on(NSWindow.willCloseNotification, viewer) { [weak self] in self?.rename.cancel() }
    }

    /// `asking`: the viewer has a question, and this window would lie over it.
    func takePlace(active: Bool = NSApp.isActive, asking: Bool = false) {
        level = Self.level(active: active, asking: asking)
        guard isVisible, let viewer, level == .normal else { return }
        order(asking ? .below : .above, relativeTo: viewer.windowNumber)
    }

    static func level(active: Bool, asking: Bool) -> NSWindow.Level { active && !asking ? .floating : .normal }

    /// It comes to the front, and somebody can type at once. If they're typing in it already, they go on.
    func show() {
        makeKeyAndOrderFront(nil)
        // SwiftUI makes its fields with the first layout, and gives none of them the keys (Fabio, 2026-12-29).
        DispatchQueue.main.async { [weak self] in self?.enterFirstField() }
    }

    /// The field that had the keys went with its way of renaming, and typing went nowhere (Fabio, 2026-12-30). Whoever goes through the ways with the arrows stays there.
    func enterNewField() {
        contentView?.layoutSubtreeIfNeeded()
        if firstResponder === self { enterFirstField() }
    }

    func enterFirstField() {
        guard !(firstResponder is NSTextView) else { return }
        contentView?.layoutSubtreeIfNeeded()
        guard let field = contentView.flatMap(Self.firstField) else { return }
        makeFirstResponder(field)
    }

    /// The topmost one that takes text, and of several beside each other the left one: Find, or Name, or the pattern.
    static func firstField(in view: NSView) -> NSView? {
        func all(_ view: NSView) -> [NSView] {
            if view.isHidden || view is NSTableView { return [] }
            if view is PatternTextView || (view as? NSTextField)?.isEditable == true { return [view] }
            return view.subviews.flatMap(all)
        }
        func place(_ field: NSView) -> (CGFloat, CGFloat) {
            let frame = field.convert(field.bounds, to: nil)
            return (-frame.maxY.rounded(), frame.minX)
        }
        return all(view).min { place($0) < place($1) }
    }

    override func close() {
        watching.forEach(NotificationCenter.default.removeObserver)
        watching = []
        super.close()
    }

    /// The close button and Command-W are Cancel. The window goes once there's nothing to rename any more.
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        rename.cancel()
        return false
    }

    /// What goes to the viewer from the menu bar's keys while this window has them. The rest is about the photo on screen, and nobody who looks at a row
    /// here means that one: Command-Delete would have moved it to the Trash.
    private static let passes: Set<String> = ["undo", "browse", "open_file", "open_folder", "settings", "help", "documentation", "quit"]

    /// Whether a command of the menu bar is the list's, or nobody's. `byKey`: with its key, and not with a click, which means the viewer.
    func takes(_ id: String, byKey: Bool) -> Bool {
        switch id {
        case "copy" where !rename.selected.isEmpty: rename.copy(rename.selected, onlyNew: false)
        case "select_all": rename.selected = Set(rename.order.map(\.id))
        default:
            guard byKey, !Self.passes.contains(id) else { return false }
            NSSound.beep()
        }
        return true
    }
}
