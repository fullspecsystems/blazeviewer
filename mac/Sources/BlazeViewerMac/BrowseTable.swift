// Browse's list (task #260), as the Mac's own table: what's in sight is all that's made, however many
// files there are, the columns can be sorted and resized, and a row can be dragged to the photo, to Finder or anywhere else.
//
// The tables never have the keyboard. Keys go through the app's one monitor to the core, which knows what each of them
// means here, on every system. So the tables draw the row the core says it's at.

import AppKit
import SwiftUI
import UniformTypeIdentifiers

/// How the photo in the viewer is marked in Browse.
///
/// The eye is a try (the owner, 2026-12-29): "the eye on the left, in the little reserved margin there", where a
/// folder has its triangle, so no name moves. It's always there for the photo on screen, so there's no rule to
/// explain. In the grid it's a badge on the picture. The outline, which goes by what's selected, stays until the owner
/// has seen the eye in a build: `BLAZE_BROWSE_MARK=outline` in the environment, or `BrowseMark` in the defaults.
enum BrowseMark: String {
    case eye, outline

    @MainActor static var now: BrowseMark = {
        let asked = ProcessInfo.processInfo.environment["BLAZE_BROWSE_MARK"] ?? UserDefaults.standard.string(forKey: "BrowseMark")
        return asked.flatMap(BrowseMark.init(rawValue:)) ?? .eye
    }()

    static let eyeID = NSUserInterfaceItemIdentifier("BrowseEye")
}

/// A box drawn from an empty place selects what it touches, as in Finder (task #361). AppKit's table has none of its own,
/// so the list and the grid each say what a box means for them.
struct BrowseBox {
    /// Whether there's nothing at this point of the table, so that a press there can begin a box.
    var isEmpty: (NSPoint) -> Bool
    /// Which items a box in the table's coordinates touches.
    var touches: (NSRect) -> IndexSet
    /// The mouse went down on an empty place and has moved.
    var began: () -> Void
    /// The items in the box are others now. `keep`: Command or Shift is held, and what was selected before stays with them.
    var picked: (IndexSet, Bool) -> Void
    /// It came up where it went down: a click on an empty place.
    var clicked: () -> Void
}

/// A table that leaves the keyboard alone and shows its row as strongly as if it had it, when the keys are Browse's.
final class BrowseNSTable: NSTableView {
    var strong = false {
        didSet { if strong != oldValue { enumerateAvailableRowViews { row, _ in row.isEmphasized = strong } } }
    }
    override var acceptsFirstResponder: Bool { false }
    override var needsPanelToBecomeKey: Bool { false }

    var box: BrowseBox?
    /// The box somebody is drawing, as one view over the rows.
    private let lasso: NSView = {
        let view = NSView()
        view.wantsLayer = true
        view.layer?.borderWidth = 1
        view.layer?.zPosition = 2
        return view
    }()

    /// When the table gets wider or narrower, what it draws by itself around the rows is drawn again: the stripe in
    /// the room below the last row. AppKit only draws that when it's told to, and otherwise shows what it drew last
    /// for the part that comes into sight. So a list that was narrow when the theme changed to dark, and was made
    /// wider then, had a white strip under its last row, on macOS 15 and on macOS 27 (light, tiles, a list, a narrow
    /// window, dark, a wide window).
    override func setFrameSize(_ newSize: NSSize) {
        let was = frame.width
        super.setFrameSize(newSize)
        guard newSize.width != was else { return }
        for view in subviews where !(view is NSTableRowView) { view.needsDisplay = true }
    }

    // MARK: Files dragged over it

    /// A drag has left the table, or it's over: for whatever a coordinator shows about it by itself.
    var dragLeft: (() -> Void)?

    override func draggingExited(_ sender: (any NSDraggingInfo)?) {
        super.draggingExited(sender)
        dragLeft?()
    }

    /// Every view is said to have this one, but a table has none of its own, and calling what isn't there raises: at the
    /// end of every drag, since AppKit tells whoever answers to it.
    override func draggingEnded(_ sender: any NSDraggingInfo) {
        if NSTableView.instancesRespond(to: #selector(NSDraggingDestination.draggingEnded(_:))) {
            super.draggingEnded(sender)
        }
        dragLeft?()
    }

    /// Around everything that's in sight: a drop would go into the folder that's listed. The table's own sign for that is
    /// a ring so pale that it's hardly seen, and in the grid it would mark a whole line of tiles for one folder.
    private let ring: NSView = {
        let view = NSView()
        view.wantsLayer = true
        view.layer?.borderWidth = 3
        view.layer?.cornerRadius = 7
        view.layer?.cornerCurve = .continuous
        view.layer?.zPosition = 3
        return view
    }()

    var ringed: Bool {
        get { ring.superview != nil }
        set {
            guard newValue else { return ring.removeFromSuperview() }
            effectiveAppearance.performAsCurrentDrawingAppearance {
                ring.layer?.borderColor = NSColor.controlAccentColor.cgColor
            }
            ring.frame = visibleRect.insetBy(dx: 3, dy: 3)
            if ring.superview == nil { addSubview(ring) }
        }
    }

    /// What a drag of this table's rows offers, where that goes by what's dragged (`BrowseDrop.offers`). `nil`: what the table was told once, as the sidebar's.
    var offers: ((NSDraggingSession) -> NSDragOperation)?

    override func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        let told = super.draggingSession(session, sourceOperationMaskFor: context)
        return offers.map { told.intersection($0(session)) } ?? told
    }

    /// A press on an empty place begins a box. Anywhere else it's the table's own: a click, or a drag of files.
    override func mouseDown(with event: NSEvent) {
        let from = convert(event.locationInWindow, from: nil)
        guard let box, event.clickCount == 1, box.isEmpty(from) else { return super.mouseDown(with: event) }
        TextFocus.leaveField(in: window)
        let keep = !event.modifierFlags.intersection([.command, .shift]).isEmpty
        var (began, last, moved): (Bool, IndexSet?, NSEvent) = (false, nil, event)
        let mask: NSEvent.EventTypeMask = [.leftMouseDragged, .leftMouseUp, .periodic]
        window?.trackEvents(matching: mask, timeout: NSEvent.foreverDuration, mode: .eventTracking) { [self] next, stop in
            guard let next else { return }
            if next.type == .leftMouseUp { return stop.pointee = true }
            // With the pointer held beyond the edge the list goes on scrolling, which only time tells.
            if next.type == .leftMouseDragged { moved = next }
            let to = convert(moved.locationInWindow, from: nil)
            if !began {
                guard hypot(to.x - from.x, to.y - from.y) > 3 else { return }
                began = true
                box.began()
                effectiveAppearance.performAsCurrentDrawingAppearance {
                    lasso.layer?.backgroundColor = NSColor.labelColor.withAlphaComponent(0.1).cgColor
                    lasso.layer?.borderColor = NSColor.labelColor.withAlphaComponent(0.35).cgColor
                }
                addSubview(lasso)
                NSEvent.startPeriodicEvents(afterDelay: 0.2, withPeriod: 0.05)
            }
            autoscroll(with: moved)
            let now = convert(moved.locationInWindow, from: nil)
            let drawn = NSRect(
                x: min(from.x, now.x), y: min(from.y, now.y), width: abs(now.x - from.x), height: abs(now.y - from.y)
            ).intersection(bounds)
            lasso.frame = drawn
            let touched = box.touches(drawn)
            if touched != last {
                last = touched
                box.picked(touched, keep)
            }
        }
        if began {
            NSEvent.stopPeriodicEvents()
            lasso.removeFromSuperview()
        } else {
            box.clicked()
        }
    }
}

/// The list's headings, with lines between the columns only. AppKit draws one before the first column as well when the list is sorted by it, and one after the last beside a scroll bar that's
/// always there. Neither is between two columns or can be dragged, and Finder has none (the owner, 2026-12-31). They're left out by a mask: a header view that draws for itself gets an older
/// look from AppKit, and what's drawn over them comes out lighter than what's beside it, as the headings blend with what's behind them.
final class BrowseHeader: NSTableHeaderView {
    private var left: [CGRect] = []

    override func viewWillDraw() {
        super.viewWillDraw()
        guard let table = tableView, let layer else { return }
        let shown = table.tableColumns.indices.filter { !table.tableColumns[$0].isHidden }.map(headerRect(ofColumn:))
        guard let first = shown.first, let last = shown.last else { return }
        // The line is the point before the edge. Below it is the one that goes all along the headings, which stays.
        let without = [first.minX, last.maxX].map { CGRect(x: $0 - 1.5, y: 2, width: 2, height: bounds.height - 6) }
        guard without != left || layer.mask == nil else { return }
        left = without
        let path = CGMutablePath()
        path.addRect(CGRect(x: -10_000, y: -1000, width: 30_000, height: 3000)) // all the rest, however wide it gets before it's drawn again
        path.addRects(without)
        let mask = CAShapeLayer()
        mask.fillRule = .evenOdd
        mask.path = path
        layer.mask = mask
    }
}

/// The sign of the photo that's in the viewer: a thin outline in the accent colour, over a row of the list or around a
/// picture of the grid. It takes no room, so no name gets shorter and nothing moves when the viewer goes on to another photo.
final class BrowseOutline: NSView {
    static let id = NSUserInterfaceItemIdentifier("BrowseInViewer")

    /// On the selection's own colour only white shows.
    var onAccent = false { didSet { if onAccent != oldValue { paint() } } }
    var radius: CGFloat = 0 { didSet { layer?.cornerRadius = radius } }

    init(width: CGFloat) {
        super.init(frame: .zero)
        identifier = Self.id
        wantsLayer = true
        layer?.borderWidth = width
        layer?.cornerCurve = .continuous
        // Over whatever else the row or the tile has.
        layer?.zPosition = 1
        isHidden = true
        paint()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    /// A click is for what's below it.
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        paint()
    }

    /// A layer keeps the colour it was given, so it's given again when the theme or the accent changes.
    private func paint() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.borderColor = (onAccent ? NSColor.alternateSelectedControlTextColor : .controlAccentColor).cgColor
        }
    }
}

extension BrowseState {
    /// Whether the photo in the viewer gets its outline. While its row is the only one that's selected, the selection says it
    /// already (the owner, 2026-12-29). `selected`: whether its row is.
    func outlines(selected: Bool) -> Bool { !(selected && self.selected == 1) }
}

final class BrowseRowView: NSTableRowView {
    private let outline = BrowseOutline(width: 1.5)
    /// A table of this style draws its selection and its stripes ten points in from either side, over the row's whole
    /// height, with corners of this many points. Measured, since AppKit doesn't say.
    private static let (inset, corner): (CGFloat, CGFloat) = if #available(macOS 26, *) { (10, 6) } else { (10, 5) }

    /// This row's photo is in the viewer, and it isn't the selection that says so.
    var inViewer = false { didSet { if inViewer != oldValue { mark() } } }

    override init(frame: NSRect) {
        super.init(frame: frame)
        addSubview(outline)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    /// The table never has the keyboard, so AppKit always says no. What's in the row hears it from AppKit all the same.
    override var isEmphasized: Bool {
        get { super.isEmphasized }
        set {
            super.isEmphasized = (superview as? BrowseNSTable)?.strong ?? false
            mark()
        }
    }

    override var isSelected: Bool { didSet { mark() } }

    private func mark() {
        // Laid out again only when the outline is another: a row is selected or not with every photo while a key is
        // held, and a layout for each of those was most of what following cost.
        let (hidden, onAccent) = (!inViewer, isSelected && isEmphasized)
        guard outline.isHidden != hidden || (!hidden && outline.onAccent != onAccent) else { return }
        outline.isHidden = hidden
        outline.onAccent = onAccent
        needsLayout = true
    }

    override func layout() {
        super.layout()
        // On the selection's own colour it lies a little inside it, in white.
        let inside: CGFloat = outline.onAccent ? 2 : 0
        outline.frame = bounds.insetBy(dx: Self.inset + inside, dy: inside)
        outline.radius = Self.corner - inside
    }

    override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        isEmphasized = false // the table knows better
    }
}

@MainActor func browseSymbol(_ name: String, size: CGFloat, _ color: NSColor) -> NSImage? {
    // Kept: a row asks for its few again whenever it's filled and whenever it's selected or not, which is with every
    // photo while a key is held. Making them anew was a good part of what following cost.
    let key = BrowseSymbols.Key(name: name, size: size, color: color)
    if let had = BrowseSymbols.kept[key] { return had }
    let how = NSImage.SymbolConfiguration(pointSize: size, weight: .regular)
        .applying(NSImage.SymbolConfiguration(hierarchicalColor: color))
    let image = NSImage(systemSymbolName: name, accessibilityDescription: nil)?.withSymbolConfiguration(how)
    BrowseSymbols.kept[key] = image
    return image
}

@MainActor private enum BrowseSymbols {
    struct Key: Hashable {
        let name: String
        let size: CGFloat
        let color: NSColor
    }
    static var kept: [Key: NSImage] = [:]
    /// The check of a checked file, by its size and whether it's on the selection's colour.
    static var checks: [String: NSImage] = [:]
}

@MainActor func browseLabel(_ size: CGFloat = NSFont.systemFontSize) -> NSTextField {
    let text = NSTextField(labelWithString: "")
    text.font = .systemFont(ofSize: size)
    text.lineBreakMode = .byTruncatingMiddle
    text.cell?.truncatesLastVisibleLine = true
    text.translatesAutoresizingMaskIntoConstraints = false
    text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    return text
}

/// How much is in a folder (task #365), as Browse writes and says it.
enum BrowseCount {
    /// "1,234", with the separator of the Mac's region.
    static func words(_ count: Int?) -> String? { count.map { $0.formatted() } }
    /// "Holiday, 12 items", for VoiceOver.
    static func said(_ name: String, _ count: Int?) -> String {
        guard let count else { return name }
        return "\(name), \(count.formatted()) \(count == 1 ? "item" : "items")"
    }
    /// The number on a folder's icon: white with a shadow, so it reads on the folder's blue in either theme, and as
    /// large as fits across the icon.
    @MainActor static func onIcon() -> NSTextField {
        let text = NSTextField(labelWithString: "")
        text.alignment = .center
        text.textColor = .white
        text.lineBreakMode = .byClipping
        let shadow = NSShadow()
        shadow.shadowColor = NSColor.black.withAlphaComponent(0.55)
        shadow.shadowBlurRadius = 1.5
        shadow.shadowOffset = NSSize(width: 0, height: -0.5)
        text.shadow = shadow
        text.identifier = onIconID
        text.saysNothing()
        return text
    }
    /// The font for these digits on an icon this wide and high.
    @MainActor static func font(_ words: String, icon: NSSize) -> NSFont {
        let most = min(max(icon.height * 0.3, 7), 22)
        let fits = icon.width * 0.78 / (CGFloat(max(words.count, 1)) * 0.62)
        return .monospacedDigitSystemFont(ofSize: max(6, min(most, fits)).rounded(), weight: .semibold)
    }
    static let atEndID = NSUserInterfaceItemIdentifier("BrowseCountAtEnd")
    static let onIconID = NSUserInterfaceItemIdentifier("BrowseCountOnIcon")
}

/// What Finder shows for a file whose picture isn't there, by its name alone. Kept, because AppKit looks it up each time.
@MainActor
enum BrowseIcon {
    private static var kept: [String: NSImage] = [:]

    /// The system's own, so it's Finder's folder on every macOS.
    static let folder = NSWorkspace.shared.icon(for: .folder)

    static func of(_ row: BrowseRow) -> NSImage {
        row.isArchive ? archive(row.name) : of(name: row.name, isFolder: row.isFolder)
    }

    static func of(name: String, isFolder: Bool = false) -> NSImage {
        let ending = isFolder ? "/" : (name as NSString).pathExtension.lowercased()
        if let had = kept[ending] { return had }
        let type = isFolder ? .folder : type(ending) ?? .data
        let icon = NSWorkspace.shared.icon(for: type)
        kept[ending] = icon
        return icon
    }

    /// Finder's icon for the archives that the Mac, or another app on it, knows. For the others Finder has a blank page, and
    /// Blaze has its own folder with a zipper (the owner, 2026-12-29).
    static func archive(_ name: String) -> NSImage {
        let ending = (name as NSString).pathExtension.lowercased()
        if let had = kept[ending] { return had }
        let known = type(ending).flatMap { $0.isDeclared ? NSWorkspace.shared.icon(for: $0) : nil }
        let icon = known ?? CoreModel.loadDoorArtwork() ?? NSWorkspace.shared.icon(for: .zip)
        kept[ending] = icon
        return icon
    }

    /// A folder that looks like a file, such as a photo library, is only found when it's asked for as that.
    private static func type(_ ending: String) -> UTType? {
        let file = UTType(filenameExtension: ending)
        guard file?.isDeclared != true else { return file }
        let package = UTType(filenameExtension: ending, conformingTo: .package)
        return package?.isDeclared == true ? package : file
    }

    private static var kinds: [String: String] = [:]

    /// "JPEG image", in the Mac's own words.
    static func kind(_ row: BrowseRow) -> String {
        if row.isFolder { return UTType.folder.localizedDescription?.localizedCapitalized ?? "Folder" }
        let ending = (row.name as NSString).pathExtension.lowercased()
        if let had = kinds[ending] { return had }
        let words = type(ending)?.localizedDescription ?? (ending.isEmpty ? "" : ending.uppercased())
        kinds[ending] = words
        return words
    }
}

/// What a right-click on a row offers.
@MainActor
final class BrowseMenu: NSObject {
    private let what: () -> Void
    private init(_ what: @escaping () -> Void) { self.what = what }
    @objc private func choose() { what() }

    static func of(_ at: BrowseAt, _ model: BrowseModel) -> NSMenu {
        let menu = NSMenu()
        fill(menu, at, model)
        return menu
    }

    /// For a row of the list or a tile of the grid.
    static func fill(_ menu: NSMenu, _ at: BrowseAt, _ model: BrowseModel) {
        // With other rows by now, what's under the pointer isn't what the core has there: nothing to offer.
        guard let r = model.row(at) else { return }
        func add(_ title: String, _ what: @escaping () -> Void) { menu.addItem(item(title, what)) }
        // A menu may be open for seconds, and the rows may be read again under it, as they are when Blaze comes to the
        // front. Every item is about the file the menu was opened on: by the time one is chosen the file is looked for
        // by its path, and if it isn't listed any more, nothing happens. What has no path, like a photo in an archive,
        // goes by its row, and a row of other rows is nobody's.
        let path = model.path(at)
        let now = { path.map { model.at(path: $0, near: at.row) } ?? at }
        add("Open") { now().map(model.open) }
        if r.isFolder { add("View Folder") { now().map(model.viewFolder) } }
        guard let url = model.url(at, isFolder: r.isFolder) else { return }
        menu.addItem(.separator())
        // As in Finder, and as Command-Delete: one of several selected rows means all of them, and any other row means that row alone. The
        // number is the core's: a folder and what's selected inside it are one.
        let several = r.selected && model.state.selected > 1
        let count = several ? model.pickedCount : 1
        // For one the field opens on its name, as in Finder, and Advanced Rename has the dialog with patterns and metadata. For several there's
        // only the dialog (the owner, 2026-12-29).
        if count > 1 {
            add(renameTitle(count, onlyFiles: model.onlyFilesPicked)) { model.renameMany(path: url.path, near: at.row) }
        } else {
            add("Rename") { model.name(path: url.path, near: at.row) }
            add("Advanced Rename…") { model.renameMany(path: url.path, near: at.row) }
        }
        // The Size column has it by itself where that costs little. This is for the rest: a share, a disc, a folder that takes long, and for several together.
        if several ? !model.onlyFilesPicked : r.isFolder {
            add("Calculate Size") { model.calculateSize(path: url.path, near: at.row) }
        }
        menu.addItem(.separator())
        let aim = model.aim(at)
        if aim.count > 0 { add(trashTitle(aim.count)) { model.trashAimed(aim.menu) } }
        place(menu, url, isFolder: r.isFolder, model)
        if r.isFolder { putChecked(menu, into: url.path, model) }
        // The checks are the viewer's, and the commands here are about the blue rows. This makes the one the other (the owner asked for it, 2026-12-29).
        let (files, checked) = several ? model.toCheck : (r.isFolder ? 0 : 1, r.checked)
        if files > 0 || model.state.checked > 0 { menu.addItem(.separator()) }
        if files > 0 { add(checkTitle(files, checked: checked)) { model.check(path: url.path, near: at.row) } }
        if model.state.checked > 0 { add("Select Checked Files") { model.pickChecked() } }
    }

    /// "Rename 12 Files…", for several. A large number is written as the list under the menu writes it: "1,200".
    static func renameTitle(_ count: Int, onlyFiles: Bool) -> String {
        "Rename \(count.formatted()) \(onlyFiles ? "Files" : "Items")…"
    }

    /// "Check 12 Files", or "Check" for one. When all of them are, it takes the checks away.
    static func checkTitle(_ count: Int, checked: Bool) -> String {
        (checked ? "Uncheck" : "Check") + (count > 1 ? " \(count.formatted()) Files" : "")
    }

    /// "Move 12 Items to Trash", or "Move to Trash" for one.
    static func trashTitle(_ count: Int) -> String {
        count > 1 ? "Move \(count.formatted()) Items to Trash" : "Move to Trash"
    }

    /// Move and Copy for the checked files, into the folder of a row or into the one that's listed.
    static func putChecked(_ menu: NSMenu, into folder: String, _ model: BrowseModel) {
        guard let titles = model.putCheckedTitles(into: folder) else { return }
        if !menu.items.isEmpty { menu.addItem(.separator()) }
        let to = folder.isEmpty ? model.putCheckedTo : folder
        menu.addItem(item(titles.move) { model.putChecked(into: to, moving: true) })
        menu.addItem(item(titles.copy) { model.putChecked(into: to, moving: false) })
    }

    /// For the empty part of the list or the grid: it's about the folder that's listed, as in Finder.
    static func fillEmpty(_ menu: NSMenu, _ model: BrowseModel) {
        model.pickNone()
        if model.canMakeFolder { menu.addItem(item("New Folder") { model.makeFolder() }) }
        putChecked(menu, into: "", model)
    }

    /// What can be done with a file or folder wherever it's listed.
    static func place(_ menu: NSMenu, _ url: URL, isFolder: Bool, _ model: BrowseModel) {
        func add(_ title: String, _ what: @escaping () -> Void) { menu.addItem(item(title, what)) }
        menu.addItem(.separator())
        if isFolder {
            if model.pins.contains(url.path) {
                add("Unpin from Sidebar") { model.unpin(url.path) }
            } else {
                add("Pin to Sidebar") { model.pin(url.path) }
            }
        }
        add("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([url]) }
        add("Copy Path") {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(url.path, forType: .string)
        }
    }

    static func item(_ title: String, _ what: @escaping () -> Void) -> NSMenuItem {
        let target = BrowseMenu(what)
        let item = NSMenuItem(title: title, action: #selector(choose), keyEquivalent: "")
        item.target = target
        item.representedObject = target // a menu item doesn't hold on to its target
        return item
    }
}

/// What stays in sight while somebody drags the slider for the size: the row they're at, or else the one that was on top
/// when they began. Without the memory of that, a grid would slip away a line at a time.
@MainActor
final class BrowseHold {
    /// What can be seen of the rows. The headers lie over the top of the list.
    static func sight(_ scroll: NSScrollView) -> NSRect {
        let (all, insets) = (scroll.contentView.bounds, scroll.contentView.contentInsets)
        return NSRect(
            x: all.minX, y: all.minY + insets.top, width: all.width, height: max(0, all.height - insets.top - insets.bottom))
    }

    struct Spot: Equatable {
        /// The item and how far below the top of the view its line begins.
        var item: Int
        var below: CGFloat
        var isFocus: Bool
    }

    /// A row or a line of tiles is to be in sight, as the photo goes on.
    ///
    /// One step away it's brought in by as little as it takes, so the list moves a row at a time. From further off
    /// than a page, as after Shuffle or Home, it's put in the middle, where what's around it can be seen.
    ///
    /// `fast`: the photo is changing many times a second, under a held key. Then the list turns a page instead: the row
    /// goes to the far edge and runs through what's in sight before the next page comes. A row at a time would be a
    /// blur at that pace, and it costs: every row that comes into sight is made and laid out, and AppKit lays the
    /// window out once for each scroll. In the test Mac that took a sixth of the photos per second from the viewer.
    ///
    /// `near`: how the table brings one in from close by.
    static func bring(_ rect: NSRect, intoSightOf scroll: NSScrollView, fast: Bool = false, near: () -> Void) {
        let sight = sight(scroll)
        guard !sight.contains(rect) else { return }
        let far = rect.maxY < sight.minY - sight.height || rect.minY > sight.maxY + sight.height
        guard far || fast else { return near() }
        let clip = scroll.contentView
        let (top, bottom) = (clip.contentInsets.top, clip.contentInsets.bottom)
        let most = max((scroll.documentView?.frame.height ?? 0) - clip.bounds.height + bottom, -top)
        // The middle; or, turning a page, the first row of the next one, or the last of the one before.
        let wanted = far ? rect.midY - sight.height / 2 : rect.minY >= sight.minY ? rect.minY : rect.maxY - sight.height
        clip.scroll(to: NSPoint(x: clip.bounds.minX, y: min(max(wanted - top, -top), most)))
        scroll.reflectScrolledClipView(clip)
    }

    /// Whether the photo is changing so fast that the list turns pages: two changes within this time.
    static let fastWithin: TimeInterval = 0.15

    private var spot: Spot?
    /// Where the view was after that. Somewhere else means that somebody has scrolled.
    private var left: CGFloat?
    /// The view says at once that it was scrolled, also when that was done from here.
    private var busy = false

    /// The bar for checked files is there.
    private var bar = false

    /// The bar for checked files has come and takes its room from the end of the list. The rows stay where they are, except when it covers the selected one: that's
    /// what somebody has just checked, and it would be gone (Fabio, 2026-12-30). Then the list scrolls by as little as it takes.
    func uncover(_ scroll: NSScrollView, _ table: NSTableView, line: Int?, bar: Bool) {
        let came = bar && !self.bar
        self.bar = bar
        guard came, let line, line < table.numberOfRows, Self.sight(scroll).contains(table.rect(ofRow: line)) else { return }
        // Once it has been laid out.
        DispatchQueue.main.async { [weak table] in
            guard let table, line < table.numberOfRows else { return }
            table.scrollRowToVisible(line)
        }
    }

    func scrolled(_ scroll: NSScrollView) {
        if !busy, let left, abs(left - scroll.contentView.bounds.minY) > 1 { (spot, self.left) = (nil, nil) }
    }

    /// Before the change. `columns`: how many items a line has.
    func hold(_ scroll: NSScrollView, _ table: NSTableView, focus: Int?, columns: Int = 1) -> Spot? {
        scrolled(scroll)
        let sight = Self.sight(scroll)
        let lines = table.rows(in: sight)
        guard lines.length > 0 else { return nil }
        let top = sight.minY
        if let focus, NSLocationInRange(focus / columns, lines) {
            spot = Spot(item: focus, below: table.rect(ofRow: focus / columns).minY - top, isFocus: true)
        } else if spot == nil || spot!.isFocus {
            spot = Spot(item: lines.location * columns, below: 0, isFocus: false)
        }
        return spot
    }

    /// After it.
    func keep(_ spot: Spot, _ scroll: NSScrollView, _ table: NSTableView, columns: Int = 1) {
        let line = spot.item / columns
        guard line < table.numberOfRows else { return }
        let clip = scroll.contentView
        let row = table.rect(ofRow: line)
        // As far down as it was, but all of it in sight.
        let below = max(0, min(spot.below, Self.sight(scroll).height - row.height))
        let y = row.minY - below - clip.contentInsets.top
        let to = clip.constrainBoundsRect(NSRect(origin: NSPoint(x: clip.bounds.minX, y: y), size: clip.bounds.size))
        busy = true
        clip.scroll(to: to.origin)
        scroll.reflectScrolledClipView(clip)
        busy = false
        left = clip.bounds.minY
    }
}

// MARK: - The list

/// The first column: the small picture, with a check on its corner, and the name. Nothing beside the name comes and goes,
/// so it's always where it was and as long (the owner, 2026-12-29).
final class BrowseNameCell: NSTableCellView {
    /// Where a folder's number is (task #365): grey at the end of the name's column, or small on the folder's icon
    /// where the column is too narrow for that. The list says which, the same for every row, so nothing jumps from
    /// row to row.
    enum Counts { case atEnd, onIcon }

    /// The room a number has at the end of a row: enough for "9,999". A folder's row keeps it while its number isn't
    /// there yet, so that no name is shortened again when it arrives.
    static let countRoom: CGFloat = {
        let font = NSFont.monospacedDigitSystemFont(ofSize: NSFont.systemFontSize - 1, weight: .regular)
        return ("9,999" as NSString).size(withAttributes: [.font: font]).width.rounded(.up)
    }()
    /// How wide the name's column has to be for the numbers at its end, with pictures of this size: the name keeps
    /// room for some ten letters.
    static func counts(column: CGFloat, size: CGFloat) -> Counts {
        column >= nameLeading(size: size, depth: 0) + 72 + 6 + countRoom + 4 ? .atEnd : .onIcon
    }

    /// How much room the picture gets in a row, and how high the row is. Three to two, as most photos are. At the smallest
    /// size a row is as high as Finder's.
    static func picture(_ size: CGFloat) -> NSSize { NSSize(width: (size * 1.5).rounded(), height: size) }
    static func row(_ size: CGFloat) -> CGFloat { size + max(4, (size / 5).rounded()) }
    /// Where the name begins in its cell: after the room for the triangle, the picture and the space between them.
    static func nameLeading(size: CGFloat, depth: Int) -> CGFloat { indent(depth) + 14 + 1 + picture(size).width + 9 }
    /// Deep down there'd be no room left for the names.
    private static func indent(_ depth: Int) -> CGFloat { CGFloat(min(depth, 8)) * 16 - 3 }

    private var room: [NSLayoutConstraint] = []
    private let image = NSImageView()
    private let name = browseLabel()
    private let check = NSImageView()
    var showsCheck: Bool { !check.isHidden }
    /// The check's size in points. It has to be readable on a picture of 16 points, and not cover one of 64.
    private var badge: CGFloat = 12
    private let arrow = NSButton()
    /// The photo in the viewer has an eye where a folder has its triangle (`BrowseMark`). A folder that the photo is somewhere inside of has it after its
    /// name, as in the sidebar (the owner, 2026-12-29).
    private let eye = NSImageView()
    private var eyeAtArrow: NSLayoutConstraint?
    private var eyeAfterName: NSLayoutConstraint?
    private var indent: NSLayoutConstraint?
    /// How far the check hangs below the picture.
    private var drop: NSLayoutConstraint?
    private var toggled: (() -> Void)?
    private let count = browseLabel(NSFont.systemFontSize - 1)
    private let onIcon = BrowseCount.onIcon()
    /// The name ends at the row's end, or before the number.
    private var nameToEnd: NSLayoutConstraint?
    private var nameToCount: NSLayoutConstraint?
    private var onIconDown: NSLayoutConstraint?

    override init(frame: NSRect) {
        super.init(frame: frame)
        count.font = .monospacedDigitSystemFont(ofSize: NSFont.systemFontSize - 1, weight: .regular)
        count.alignment = .right
        count.textColor = .secondaryLabelColor
        count.lineBreakMode = .byClipping
        // The name gives way, and the number stays whole.
        count.setContentCompressionResistancePriority(.required, for: .horizontal)
        count.identifier = BrowseCount.atEndID
        count.saysNothing()
        count.isHidden = true
        onIcon.translatesAutoresizingMaskIntoConstraints = false
        onIcon.isHidden = true
        image.imageScaling = .scaleProportionallyUpOrDown
        image.wantsLayer = true
        image.layer?.cornerRadius = 3
        image.layer?.masksToBounds = true
        // The row says its name, and "in the viewer" where the eye is: a screen reader needn't hear "document" and "show" beside that.
        image.saysNothing()
        eye.saysNothing()
        // A thin shadow, so that the check stands out on any picture.
        check.wantsLayer = true
        check.layer?.shadowOpacity = 0.4
        check.layer?.shadowRadius = 1
        check.layer?.shadowOffset = .zero
        arrow.isBordered = false
        arrow.imagePosition = .imageOnly
        arrow.target = self
        arrow.action = #selector(press)
        arrow.refusesFirstResponder = true
        eye.identifier = BrowseMark.eyeID
        for v in [image, check, arrow, eye] { v.translatesAutoresizingMaskIntoConstraints = false }
        for v in [arrow, eye, image, name, check, count, onIcon] { addSubview(v) }
        textField = name
        let indent = arrow.leadingAnchor.constraint(equalTo: leadingAnchor)
        self.indent = indent
        let nameToEnd = name.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor, constant: -2)
        let nameToCount = name.trailingAnchor.constraint(lessThanOrEqualTo: count.leadingAnchor, constant: -6)
        (self.nameToEnd, self.nameToCount) = (nameToEnd, nameToCount)
        // In the middle between the row's edge and the picture, which it would nearly touch otherwise (the owner, 2026-12-29).
        let eyeAtArrow = eye.centerXAnchor.constraint(equalTo: arrow.centerXAnchor, constant: -1)
        self.eyeAtArrow = eyeAtArrow
        eyeAfterName = eye.leadingAnchor.constraint(equalTo: name.trailingAnchor, constant: 5)
        let onIconDown = onIcon.centerYAnchor.constraint(equalTo: image.centerYAnchor)
        self.onIconDown = onIconDown
        let drop = check.bottomAnchor.constraint(equalTo: image.bottomAnchor, constant: 2)
        self.drop = drop
        room = [image.widthAnchor, image.heightAnchor].map { $0.constraint(equalToConstant: 30) }
        NSLayoutConstraint.activate([
            indent,
            arrow.widthAnchor.constraint(equalToConstant: 14),
            arrow.heightAnchor.constraint(equalTo: heightAnchor),
            arrow.centerYAnchor.constraint(equalTo: centerYAnchor),
            // In the triangle's room, so it's in front of its own picture at any depth and takes none from the name.
            eyeAtArrow,
            eye.centerYAnchor.constraint(equalTo: centerYAnchor),
            image.leadingAnchor.constraint(equalTo: arrow.trailingAnchor, constant: 1),
            image.centerYAnchor.constraint(equalTo: centerYAnchor),
            name.leadingAnchor.constraint(equalTo: image.trailingAnchor, constant: 9),
            nameToEnd,
            name.centerYAnchor.constraint(equalTo: centerYAnchor),
            count.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4),
            count.centerYAnchor.constraint(equalTo: centerYAnchor),
            count.widthAnchor.constraint(greaterThanOrEqualToConstant: Self.countRoom),
            onIcon.centerXAnchor.constraint(equalTo: image.centerXAnchor),
            onIconDown,
            // On the picture's lower corner, reaching a little into the space before the name. It takes no room.
            check.trailingAnchor.constraint(equalTo: image.trailingAnchor, constant: 4),
            drop,
        ] + room)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    /// `toggled`: for a folder, whose triangle shows what's in it below its row. `counts`: where a folder's number goes.
    func show(
        _ row: BrowseRow, _ picture: NSImage?, size: CGFloat, counts: Counts = .atEnd, toggled: @escaping () -> Void = {}
    ) {
        self.toggled = toggled
        // A number that isn't known draws nothing, and 0 is a number. At the row's end a folder keeps the room.
        let words = row.isFolder ? BrowseCount.words(row.count) : nil
        let atEnd = counts == .atEnd && row.isFolder
        if count.isHidden == atEnd {
            count.isHidden = !atEnd
            // Never both at once, or they can't be met.
            (atEnd ? nameToEnd : nameToCount)?.isActive = false
            (atEnd ? nameToCount : nameToEnd)?.isActive = true
        }
        count.stringValue = atEnd ? words ?? "" : ""
        let small = counts == .onIcon ? words : nil
        onIcon.isHidden = small == nil
        if let small {
            // A folder's icon is as wide as it's high, in the middle of the picture's room.
            onIcon.stringValue = small
            onIcon.font = BrowseCount.font(small, icon: NSSize(width: size, height: size))
            // On the folder's front, which begins below its tab.
            onIconDown?.constant = (size * 0.09).rounded()
        }
        let box = Self.picture(size)
        (room[0].constant, room[1].constant) = (box.width, box.height)
        isOpen = row.isOpen
        arrow.isHidden = !row.isFolder
        arrow.says(row.isOpen ? "Collapse \(row.name)" : "Expand \(row.name)")
        indent?.constant = Self.indent(row.depth)
        name.stringValue = row.name
        toolTip = row.folder.isEmpty ? row.name : "\(row.folder)/\(row.name)"
        check.isHidden = !row.checked
        placeEye(row.here && BrowseMark.now == .eye)
        badge = size < 24 ? 10 : size < 40 ? 12 : 14
        // In a low row there's no room below the picture, and the outline of the photo in the viewer runs there.
        drop?.constant = size < 24 ? 0 : 2
        setAccessibilityLabel(row.here ? "\(row.name), in the viewer" : BrowseCount.said(row.name, row.isFolder ? row.count : nil))
        image.image = picture ?? BrowseIcon.of(row)
        paint()
    }

    private var isOpen = false
    @objc private func press() { toggled?() }

    /// While a key is held only this changes, and the core isn't asked for the row: whether its photo is in the viewer.
    func mark(here: Bool) {
        let shown = here && BrowseMark.now == .eye
        guard eye.isHidden == shown else { return }
        placeEye(shown)
        if shown { paint() } // a hidden eye isn't painted
    }

    private func placeEye(_ shown: Bool) {
        eye.isHidden = !shown
        // A folder's name gives way to it at its end, if it has to, and never moves.
        let after = shown && !arrow.isHidden
        guard eyeAfterName?.isActive != after else { return }
        (after ? eyeAtArrow : eyeAfterName)?.isActive = false
        (after ? eyeAfterName : eyeAtArrow)?.isActive = true
        nameToEnd?.constant = after ? -20 : -2
        nameToCount?.constant = after ? -24 : -6
    }

    private func paint() {
        let strong = backgroundStyle == .emphasized
        // Only what's in sight, and only when it's another: a file's triangle and every row's eye but one are hidden,
        // and giving a button its image again has it measured and drawn again. With 40 rows filled for a page turn
        // under a held key, that was a third of what filling them cost.
        if !arrow.isHidden {
            let triangle = browseSymbol(isOpen ? "chevron.down" : "chevron.right", size: 9, strong ? .white : .secondaryLabelColor)
            if arrow.image !== triangle { arrow.image = triangle }
        }
        if !eye.isHidden {
            // In the colour of the name beside it.
            let eyes = browseSymbol("eye.fill", size: 9, strong ? .white : .labelColor)
            if eye.image !== eyes { eye.image = eyes }
        }
        let grey: NSColor = strong ? .alternateSelectedControlTextColor.withAlphaComponent(0.85) : .secondaryLabelColor
        if !count.isHidden, count.textColor != grey { count.textColor = grey }
        // Only a checked file has one to show.
        guard !check.isHidden else { return }
        let which = "\(badge) \(strong)"
        if let had = BrowseSymbols.checks[which] {
            check.image = had
        } else {
            let colours: [NSColor] = strong ? [.controlAccentColor, .white] : [.white, .controlAccentColor]
            check.image = NSImage(systemSymbolName: "checkmark.circle.fill", accessibilityDescription: "Checked")?
                .withSymbolConfiguration(.init(pointSize: badge, weight: .regular).applying(.init(paletteColors: colours)))
            BrowseSymbols.checks[which] = check.image
        }
    }

    override var backgroundStyle: NSView.BackgroundStyle { didSet { paint() } }
}

private final class BrowseTextCell: NSTableCellView {
    private let text = browseLabel()

    init(right: Bool) {
        super.init(frame: .zero)
        text.textColor = .secondaryLabelColor
        text.alignment = right ? .right : .left
        text.lineBreakMode = .byTruncatingTail
        addSubview(text)
        textField = text
        NSLayoutConstraint.activate([
            text.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 2),
            text.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -2),
            text.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    func show(_ words: String, help: String? = nil) {
        text.stringValue = words
        toolTip = help
    }

    override var backgroundStyle: NSView.BackgroundStyle {
        didSet { text.textColor = backgroundStyle == .emphasized ? .alternateSelectedControlTextColor : .secondaryLabelColor }
    }
}

struct BrowseList: NSViewRepresentable {
    let model: BrowseModel
    let width: CGFloat

    func makeCoordinator() -> Coordinator { Coordinator(model) }

    func makeNSView(context: Context) -> NSScrollView { context.coordinator.make() }

    func updateNSView(_ view: NSScrollView, context: Context) {
        context.coordinator.show(model.state, width: width)
    }

    @MainActor
    final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate, NSMenuDelegate {
        private enum Column: String, CaseIterable {
            /// `folder` is there by itself, among files that are viewed together from several folders (task #361).
            case name, folder, modified, size, kind
            var title: String {
                switch self {
                case .name: "Name"
                case .folder: "Folder"
                case .modified: "Date Modified"
                case .size: "Size"
                case .kind: "Kind"
                }
            }
            /// The core's number for this order.
            var order: Int {
                switch self {
                case .folder: 0
                case .name: 1
                case .size: 2
                case .modified: 3
                case .kind: 4
                }
            }
            var id: NSUserInterfaceItemIdentifier { .init(rawValue) }
        }

        private let model: BrowseModel
        private let table = BrowseNSTable()
        private let scroll = NSScrollView()
        private var shown: BrowseState?
        private var width: CGFloat = 0
        /// What was said last about the rows in sight.
        private var seen: (version: UInt64, first: Int, last: Int, pixels: Int, sizes: Bool)?
        private var size: CGFloat = 0
        private let place = BrowseHold()
        /// Setting the table to what the core says isn't somebody sorting it.
        private var telling = false

        init(_ model: BrowseModel) { self.model = model }

        // MARK: A new name

        private(set) lazy var renaming = BrowseRename(model, in: table) { [unowned self] row in renamePlace(row) }

        /// Open the field for a new name on this row. `BrowseModel.beginName` is how somebody asks for it.
        /// `false`: these aren't the rows that are drawn, so not yet.
        @discardableResult func rename(_ at: BrowseAt) -> Bool {
            guard shown?.version == at.version else { return false }
            renaming.begin(at)
            return true
        }

        /// Over the name, as wide as what's left of its column.
        private func renamePlace(_ row: Int) -> BrowseRename.Place? {
            let column = table.column(withIdentifier: Column.name.id)
            guard let now = shown, row < now.rows, row < table.numberOfRows, column >= 0 else { return nil }
            let cell = table.frameOfCell(atColumn: column, row: row)
            // The field's own edge and the space inside it, so the letters stay where they were.
            let from = cell.minX + BrowseNameCell.nameLeading(size: size, depth: model.row(row).depth) - 6
            return .init(frame: NSRect(x: from, y: (cell.midY - 11).rounded(), width: max(60, cell.maxX - from), height: 22))
        }

        private func column(_ c: Column) -> NSTableColumn {
            let column = NSTableColumn(identifier: c.id)
            column.title = c.title
            // As in Finder: names, folders and kinds from A on, the newest and the largest first.
            column.sortDescriptorPrototype = NSSortDescriptor(
                key: c.rawValue, ascending: c == .name || c == .kind || c == .folder)
            switch c {
            case .name: (column.minWidth, column.width) = (110, 220)
            case .folder: (column.minWidth, column.width, column.maxWidth) = (70, 100, 240)
            case .modified: (column.minWidth, column.width, column.maxWidth) = (92, 96, 220)
            case .size: (column.minWidth, column.width, column.maxWidth) = (62, 70, 110)
            case .kind: (column.minWidth, column.width, column.maxWidth) = (80, 110, 220)
            }
            return column
        }

        func make() -> NSScrollView {
            // The folder's column comes when it has something to say (`fit`), and goes again.
            for c in Column.allCases where c != .folder { table.addTableColumn(column(c)) }
            table.columnAutoresizingStyle = .firstColumnOnlyAutoresizingStyle
            table.allowsColumnReordering = false
            table.style = .inset
            table.intercellSpacing = NSSize(width: 6, height: 0)
            table.usesAlternatingRowBackgroundColors = true // Finder's stripes
            // Several rows can be selected (task #361). The table only shows them: the core is the one that knows, because the
            // rows change under it.
            table.allowsMultipleSelection = true
            table.allowsEmptySelection = true
            table.allowsTypeSelect = false
            table.focusRingType = .none
            table.dataSource = self
            table.delegate = self
            table.target = self
            table.action = #selector(clicked)
            table.doubleAction = #selector(doubleClicked)
            // A box from below the rows. On a row a press is a click or a drag of files, as in Finder.
            table.box = BrowseBox(
                isEmpty: { [unowned table] in table.row(at: $0) < 0 },
                touches: { [unowned table] box in
                    let rows = table.rows(in: box)
                    return rows.length > 0 ? IndexSet(integersIn: rows.location..<rows.location + rows.length) : []
                },
                began: { [weak self] in self?.model.beginBox() },
                picked: { [weak self] rows, keep in
                    guard let self, let now = shown else { return }
                    model.pickRows(now.version, rows, keep: keep)
                    showSelection()
                },
                clicked: { [weak self] in self?.click(row: -1) })
            for local in [true, false] { table.setDraggingSourceOperationMask(BrowseDrop.most, forLocal: local) }
            table.offers = { BrowseDrop.offers($0) }
            table.registerForDraggedTypes([.fileURL])
            table.dragLeft = { [unowned table] in table.ringed = false }
            table.setAccessibilityLabel("Files and folders")
            let menu = NSMenu()
            menu.delegate = self
            table.menu = menu
            columnMenu.delegate = self
            table.headerView = BrowseHeader(frame: table.headerView?.frame ?? .zero)
            table.headerView?.menu = columnMenu
            scroll.documentView = table
            scroll.hasVerticalScroller = true
            scroll.autohidesScrollers = true
            scroll.contentView.postsBoundsChangedNotifications = true
            NotificationCenter.default.addObserver(
                self, selector: #selector(scrolled), name: NSView.boundsDidChangeNotification, object: scroll.contentView)
            return scroll
        }

        func show(_ now: BrowseState, width: CGFloat) {
            // The grid has been chosen and this is on its way out: its rows aren't laid out as high as the grid's pictures.
            guard !now.grid else { return renaming.close() }
            model.namer = { [weak self] at in self?.rename(at) ?? false }
            model.follower = { [weak self] numbers in self?.follow(numbers) }
            // The refresh that comes when a held key is let go: from here on everything is drawn from the rows again.
            following = false
            if followed?.version != now.version { followed = nil }
            defer {
                renaming.follow()
                // A new folder's row has just been drawn, and its name is to be typed. Not in the middle of SwiftUI's update.
                if model.waitsForAName { DispatchQueue.main.async { [weak model] in model?.beginWanted() } }
            }
            let was = shown
            shown = now
            table.strong = now.hasKeys
            // A narrow list says less, and the names stay readable.
            let folders = (model.viewing.map { $0.here && $0.folders > 1 } ?? false) || model.checkedFiles.here && model.checkedFiles.folders > 1
            if width != self.width || folders != withFolder {
                withFolder = folders
                fit(to: width)
            }
            tellOrder(now)
            let resized = now.size != size
            let stays = resized ? place.hold(scroll, table, focus: now.focus) : nil
            if resized {
                size = now.size
                // How many rows first, then how high, as in the grid: the table lays out the rows it knows as soon as it
                // hears of their height. Here a row past the end is only empty, but nobody needs it laid out.
                table.noteNumberOfRowsChanged()
                table.rowHeight = BrowseNameCell.row(size)
            }
            if was?.version != now.version || resized {
                table.reloadData()
            } else if was != now {
                renew()
            }
            // Read when the core says it's another, and after the rows were made again.
            if was?.selection != now.selection || was?.version != now.version || resized { showSelection() }
            if was?.folder != now.folder || (was?.filter != now.filter && was?.version != now.version) {
                // Somewhere else: where somebody was, or at the top.
                let top = was?.folder != now.folder ? now.top ?? 0 : 0
                let begin = { [weak self] in
                    guard let self, shown?.version == now.version else { return }
                    if top < now.rows { scroll(to: top) }
                    if let f = now.focus { table.scrollRowToVisible(f) }
                }
                // Before it has been laid out there's no room for any row, and the selected one would come to the very top, with what's above it out of sight.
                begins = scroll.contentSize.height > 1 ? nil : begin
                if begins == nil { begin() }
            } else if let f = now.focus, was?.focus != f || was?.version != now.version && was?.focus != nil {
                table.scrollRowToVisible(f)
            } else if let stays {
                place.keep(stays, scroll, table)
            }
            place.uncover(scroll, table, line: now.focus, bar: model.checkedActions != nil)
            DispatchQueue.main.async { [weak self] in self?.scrolled() }
        }

        // MARK: Columns

        /// The columns somebody wants beside the name. The one chosen last goes first when there isn't room for all.
        /// Kind isn't among them at the beginning (the owner, 2026-12-29): the name says it already.
        private static let chosenKey = "BrowseColumns"
        private var chosen: [Column] {
            get {
                let kept = UserDefaults.standard.stringArray(forKey: Self.chosenKey)
                return kept?.compactMap(Column.init(rawValue:)) ?? [.size, .modified]
            }
            set { UserDefaults.standard.set(newValue.map(\.rawValue), forKey: Self.chosenKey) }
        }

        /// A right-click on the headers, as in Finder.
        private let columnMenu = NSMenu()

        private func fillColumnMenu() {
            let chosen = chosen
            for c in Column.allCases where c != .name && c != .folder {
                let item = NSMenuItem(title: c.title, action: #selector(chooseColumn), keyEquivalent: "")
                item.target = self
                item.representedObject = c.rawValue
                item.state = chosen.contains(c) ? .on : .off
                columnMenu.addItem(item)
            }
        }

        @objc private func chooseColumn(_ item: NSMenuItem) {
            guard let c = (item.representedObject as? String).flatMap(Column.init(rawValue:)) else { return }
            let others = chosen.filter { $0 != c }
            chosen = others.count < chosen.count ? others : [c] + others
            fit(to: width)
            scrolled()
        }

        /// Files from several folders are viewed together, and Browse lists them: each says which folder it's from.
        private var withFolder = false

        /// A narrow list says less, and the names get what's left over. The folder goes first where it's shown: it tells
        /// two files of the same name apart. What somebody has chosen stays as it is for everywhere else.
        private func fit(to width: CGFloat) {
            self.width = width
            let has = table.tableColumn(withIdentifier: Column.folder.id)
            if withFolder, has == nil {
                // Beside the name, where Finder has "Where" in a search.
                table.addTableColumn(column(.folder))
                table.moveColumn(table.numberOfColumns - 1, toColumn: 1)
            } else if !withFolder, let has {
                table.removeTableColumn(has)
            }
            // The first one leaves the names this much, and those after it more.
            var (taken, least): (CGFloat, CGFloat) = (0, 150)
            var fits: Set<Column> = [.name]
            for c in (withFolder ? [.folder] : []) + chosen {
                guard let column = table.tableColumn(withIdentifier: c.id) else { continue }
                let needs = column.minWidth + table.intercellSpacing.width
                guard width >= least + taken + needs else { break }
                fits.insert(c)
                taken += needs
                least = 210
            }
            for c in Column.allCases { table.tableColumn(withIdentifier: c.id)?.isHidden = !fits.contains(c) }
            table.frame.size.width = width
            table.sizeToFit()
        }

        /// Where the list begins, until there's room for it to begin anywhere.
        private var begins: (() -> Void)?

        private func scroll(to row: Int) {
            // The table keeps a little room above its first row. Without it the row would touch the headings (Fabio, 2026-12-30).
            let above = row == 0 ? 0 : table.rect(ofRow: row).minY
            scroll.contentView.scroll(to: NSPoint(x: 0, y: above - scroll.contentView.contentInsets.top))
            scroll.reflectScrolledClipView(scroll.contentView)
        }

        // MARK: Following while a key is held

        /// Between the first step of a held key and the refresh that comes when it's let go.
        private var following = false
        /// The numbers that were followed last, and when the list was last scrolled for them.
        private var followed: BrowseModel.Follow?
        private var turned: TimeInterval = 0
        /// The time, for telling a held key from single steps. A test has its own.
        var clock: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }

        /// The photo on screen is another, or the selected row is. The model says so in the frame it happens: with every
        /// single step, and while a key is held, when nothing is refreshed until it's let go. Three things move and the
        /// core isn't asked for a row: the eye, the blue rows, and what's in sight. The core isn't told what's in sight
        /// either, or it would read pictures for rows that fly past. Rows that come into sight are filled as always, and
        /// the core has them right by then.
        ///
        /// What's kept in sight (the owner, 2026-12-29: "the item we're viewing doesn't scroll into view; in my opinion,
        /// it should"): while the photo has the keys, the photo's row, whatever is selected. While Browse has them, the
        /// selected row as before: a slideshow mustn't take the list away from somebody who is working in it. Only when
        /// that row is another one. So nothing scrolls because the keys changed sides, and nothing pulls the list back
        /// from where somebody has scrolled it with the wheel until the next photo comes.
        func follow(_ numbers: BrowseModel.Follow) {
            guard let now = shown, !now.grid, numbers.version == now.version else { return }
            let before = followed
            followed = numbers
            following = true
            // Every row the table has made, not only those in sight: it keeps some beyond either end, and one of them
            // would come back into sight with the eye it had.
            let name = table.column(withIdentifier: Column.name.id)
            let alone = numbers.focus == numbers.here
            table.enumerateAvailableRowViews { line, row in
                let here = row == numbers.here
                if name >= 0 { (line.view(atColumn: name) as? BrowseNameCell)?.mark(here: here) }
                if BrowseMark.now == .outline { (line as? BrowseRowView)?.inViewer = here && !alone }
            }
            showSelection()
            let (row, was) = now.hasKeys ? (numbers.focus, before?.focus) : (numbers.here, before?.here)
            guard let row, row != was, row < table.numberOfRows else { return }
            let (time, last) = (clock(), turned)
            turned = time
            BrowseHold.bring(table.rect(ofRow: row), intoSightOf: scroll, fast: time - last < BrowseHold.fastWithin) {
                table.scrollRowToVisible(row)
            }
        }

        private func tellOrder(_ now: BrowseState) {
            // The folders' own order has a column to say so only among files viewed together from several folders.
            let by = Column.allCases.first { $0.order == now.sortBy && ($0 != .folder || withFolder) }
            // By folder and by name are the same in one folder, so its arrow says so.
            let key = by ?? (now.folder.isEmpty ? nil : .name)
            let want = key.map { [NSSortDescriptor(key: $0.rawValue, ascending: !now.reversed)] } ?? []
            for column in table.tableColumns {
                // Finder greys the ones it doesn't go by.
                let on = column.identifier == key?.id
                column.headerCell.attributedStringValue = NSAttributedString(
                    string: column.title,
                    attributes: [
                        .font: NSFont.systemFont(ofSize: 11, weight: on ? .semibold : .regular),
                        .foregroundColor: on ? NSColor.labelColor : .secondaryLabelColor,
                    ])
            }
            guard table.sortDescriptors != want else { return }
            telling = true
            table.sortDescriptors = want
            telling = false
        }

        /// The rows say it again: a picture has come, or another photo is on screen.
        private func renew() {
            // Every row the table has made, not only those in sight: it keeps some beyond either end, and shows them again as they are. The last one kept its check
            // after the bar for checked files had covered it (Fabio, 2026-12-30).
            table.enumerateAvailableRowViews { [self] line, row in
                guard row < table.numberOfRows else { return }
                (line as? BrowseRowView)?.inViewer = outlined(row)
                for (i, column) in table.tableColumns.enumerated() where i < line.numberOfColumns {
                    guard let cell = line.view(atColumn: i) as? NSView else { continue }
                    fill(cell, column, row)
                }
            }
        }

        /// Whether this row has the outline of the photo in the viewer.
        private func outlined(_ row: Int) -> Bool {
            guard let now = shown, row < now.rows else { return false }
            let r = model.row(row)
            return BrowseMark.now == .outline && r.here && now.outlines(selected: r.selected)
        }

        /// The table's blue rows are the core's selection. A press may show a row at once, and whatever came of it, this is
        /// what stands afterwards.
        private func showSelection() {
            let rows = model.selectedRows
            if table.selectedRowIndexes != rows { table.selectRowIndexes(rows, byExtendingSelection: false) }
        }

        func tableView(_ tableView: NSTableView, didAdd rowView: NSTableRowView, forRow row: Int) {
            (rowView as? BrowseRowView)?.inViewer = outlined(row)
        }

        @objc private func scrolled() {
            if scroll.contentSize.height > 1, let begin = begins {
                begins = nil
                begin()
            }
            // While a key is held the rows fly past. What's in sight is said once, when it's let go.
            guard let now = shown, now.rows > 0, !following else { return }
            let rows = table.rows(in: BrowseHold.sight(scroll))
            guard rows.length > 0 else { return }
            let (first, last) = (rows.location, min(rows.location + rows.length, now.rows) - 1)
            place.scrolled(scroll)
            let pixels = Int(BrowseNameCell.picture(now.size).width * (table.window?.backingScaleFactor ?? 2))
            let sizes = table.tableColumn(withIdentifier: Column.size.id).map { !$0.isHidden } ?? false
            guard last >= first, seen == nil || seen! != (now.version, first, last, pixels, sizes) else { return }
            seen = (now.version, first, last, pixels, sizes)
            model.inView(first, last, pixels: pixels, sizes: sizes)
        }

        // MARK: Rows

        func numberOfRows(in tableView: NSTableView) -> Int { shown?.rows ?? 0 }

        /// Row views are used again, as the cells are. Under a held key a page turn takes a page of rows out and puts
        /// another in, and every row view was made new for it: measured in the test Mac with 40 rows in sight, adding
        /// the rows was two thirds of the scroll, and the layers of all those new views most of the display after it.
        private static let rowID = NSUserInterfaceItemIdentifier("BrowseRow")

        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
            if let had = tableView.makeView(withIdentifier: Self.rowID, owner: nil) as? BrowseRowView { return had }
            let made = BrowseRowView()
            made.identifier = Self.rowID
            return made
        }

        func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
            guard let column, let which = Column(rawValue: column.identifier.rawValue) else { return nil }
            let cell = tableView.makeView(withIdentifier: column.identifier, owner: nil)
                ?? (which == .name ? BrowseNameCell() : BrowseTextCell(right: which == .size))
            cell.identifier = column.identifier
            fill(cell, column, row)
            return cell
        }

        private func fill(_ cell: NSView, _ column: NSTableColumn, _ row: Int) {
            let r = model.row(row)
            switch (cell, Column(rawValue: column.identifier.rawValue)) {
            case (let cell as BrowseNameCell, _):
                let at = at(row)
                cell.show(r, r.isFolder ? nil : model.picture(row), size: size, counts: counts) { [model] in
                    model.setOpen(at, !r.isOpen)
                }
            case (let cell as BrowseTextCell, .size): cell.show(Self.size(r))
            case (let cell as BrowseTextCell, .folder):
                let folder = Self.folder(of: model.path(at(row))) ?? r.folder
                cell.show((folder as NSString).lastPathComponent, help: folder)
            case (let cell as BrowseTextCell, .kind): cell.show(BrowseIcon.kind(r), help: BrowseIcon.kind(r))
            case (let cell as BrowseTextCell, _):
                // As in Finder: the time only where there's room for it.
                cell.show(Self.date(r, time: column.width >= 150), help: Self.date(r, time: true))
            default: break
            }
        }

        /// Where the folders' numbers are: by how wide the name's column is and how large the pictures are. One answer
        /// for all rows.
        var counts: BrowseNameCell.Counts {
            let column = table.tableColumn(withIdentifier: Column.name.id)?.width ?? 0
            return BrowseNameCell.counts(column: column, size: size)
        }

        /// The folder a file is in, from where the file is. The row's own word for it is counted from the first file's
        /// folder, so it's empty for that one and long for the others. `nil` for what has no place on a drive.
        static func folder(of path: String?) -> String? {
            path.map { ($0 as NSString).deletingLastPathComponent }.flatMap { $0.isEmpty ? nil : $0 }
        }

        /// "92 KB" and "--", as Finder writes them, and "92 KB+" for a folder that's larger than that. `formatted(.byteCount)` would say "92 kB".
        static func size(_ row: BrowseRow) -> String {
            let size = row.size.map { ByteCountFormatter.string(fromByteCount: $0, countStyle: .file) }
            return size.map { row.more ? $0 + "+" : $0 } ?? "--"
        }

        /// "Yesterday at 11:12 PM" and "Jun 15, 2025 at 9:06 AM", as Finder says it.
        static func date(_ row: BrowseRow, time: Bool) -> String {
            row.modified.map { (time ? withTime : dayOnly).string(from: $0) } ?? "--"
        }
        private static let withTime = dates(.short)
        private static let dayOnly = dates(.none)
        private static func dates(_ time: DateFormatter.Style) -> DateFormatter {
            let how = DateFormatter()
            (how.dateStyle, how.timeStyle, how.doesRelativeDateFormatting) = (.medium, time, true)
            return how
        }

        /// A wider column says more.
        func tableViewColumnDidResize(_ note: Notification) { renew() }

        /// The core says which row it is. A press may show it at once, but a click beside the rows doesn't take it away.
        func tableView(
            _ tableView: NSTableView, selectionIndexesForProposedSelection proposed: IndexSet
        ) -> IndexSet {
            proposed.isEmpty ? tableView.selectedRowIndexes : proposed
        }

        /// A drag that begins on a selected row takes all of them, which the table does by itself. On another row it's about
        /// that row alone, and that's the selection then. It doesn't change the photo.
        func tableView(
            _ tableView: NSTableView, draggingSession session: NSDraggingSession, willBeginAt screenPoint: NSPoint,
            forRowIndexes rows: IndexSet
        ) {
            guard let now = shown else { return }
            if rows != model.selectedRows { model.pickRows(now.version, rows, keep: false) }
            showSelection()
        }

        func tableView(
            _ tableView: NSTableView, draggingSession session: NSDraggingSession, endedAt point: NSPoint,
            operation: NSDragOperation
        ) {
            showSelection()
        }

        // MARK: Files dropped here (task #360)

        /// The folder that a row inside an open one is in, by the rows above it. Kept for the row the pointer is over,
        /// because a drag asks with every move of the mouse.
        private var above: (version: UInt64, row: Int, folder: Int?)?

        private func folderRow(above row: Int, depth: Int, version: UInt64) -> Int? {
            if let above, above.version == version, above.row == row { return above.folder }
            let found = stride(from: row - 1, through: 0, by: -1).first { model.row($0).depth < depth }
            above = (version, row, found)
            return found
        }

        /// Where a drop at this point of the table would go, as in Finder: into the folder whose row is there, into the
        /// open folder that a file there is in, or else into the folder that's listed. `row`: the one that shows it, and
        /// -1 for the folder that's listed, which the table shows by a ring around all of itself.
        func dropPlace(at point: NSPoint) -> (folder: String, row: Int)? {
            guard let now = shown, model.has(at(0)) else { return nil }
            let row = table.row(at: point)
            if row >= 0, row < now.rows {
                let r = model.row(row)
                if r.isFolder, !r.isArchive, let path = model.path(at(row)) { return (path, row) }
                if r.depth > 0, let folder = folderRow(above: row, depth: r.depth, version: now.version),
                    let path = model.path(at(folder))
                {
                    return (path, folder)
                }
            }
            return model.canMakeFolder ? (now.folder, -1) : nil
        }

        private func drop(_ info: any NSDraggingInfo) -> (folder: String, row: Int, plan: BrowseDrop.Plan)? {
            guard let place = dropPlace(at: table.convert(info.draggingLocation, from: nil)),
                let plan = BrowseDrop.plan(
                    model, BrowseDrop.dragged(info).paths, into: place.folder, allowed: info.draggingSourceOperationMask,
                    keys: BrowseDrop.keys())
            else { return nil }
            return (place.folder, place.row, plan)
        }

        func tableView(
            _ tableView: NSTableView, validateDrop info: any NSDraggingInfo, proposedRow row: Int,
            proposedDropOperation operation: NSTableView.DropOperation
        ) -> NSDragOperation {
            let drop = drop(info)
            // A folder's row shows by the table's own sign that the drop goes into it. The folder that's listed has the
            // ring, as in the grid.
            table.ringed = drop.map { $0.row < 0 } ?? false
            guard let drop else { return [] }
            tableView.setDropRow(drop.row, dropOperation: .on)
            return drop.plan.sign
        }

        func tableView(
            _ tableView: NSTableView, acceptDrop info: any NSDraggingInfo, row: Int, dropOperation: NSTableView.DropOperation
        ) -> Bool {
            table.ringed = false
            guard let drop = drop(info) else { return false }
            return model.put(BrowseDrop.dragged(info).paths, into: drop.folder, drop.plan.how, ours: info.draggingSource != nil)
        }

        func tableView(_ tableView: NSTableView, sortDescriptorsDidChange old: [NSSortDescriptor]) {
            guard !telling, let now = tableView.sortDescriptors.first, let key = now.key,
                let by = Column(rawValue: key)
            else { return }
            model.setSort(by.order, reversed: !now.ascending)
        }

        // MARK: Clicks

        @objc private func clicked() {
            // A click on a heading sorts and comes here as well, as one beside the rows. What's selected stays then (Fabio, 2026-12-31).
            if let event = NSApp.currentEvent, isOnHeading(event) { return }
            click(row: table.clickedRow, with: NSApp.currentEvent?.modifierFlags ?? [])
        }

        func isOnHeading(_ event: NSEvent) -> Bool {
            guard let header = table.headerView, header.window != nil, event.window === header.window,
                [.leftMouseDown, .leftMouseUp, .leftMouseDragged].contains(event.type)
            else { return false }
            return header.bounds.contains(header.convert(event.locationInWindow, from: nil))
        }
        @objc private func doubleClicked() { open(row: table.clickedRow) }

        /// A row of the table as it's drawn: with the version of the rows that were shown, not of those the model has by now.
        private func at(_ row: Int) -> BrowseAt { BrowseAt(row: row, version: shown?.version ?? 0) }

        /// A click on this row of the table as it's drawn, or beside the rows. With Command the row joins the selection or
        /// leaves it, with Shift everything through to it is selected, and neither changes the photo.
        func click(row: Int, with keys: NSEvent.ModifierFlags = []) {
            defer { showSelection() }
            TextFocus.leaveField(in: table.window)
            // Beside the rows: nothing is selected then, as in Finder, and the keys are for the list all the same.
            if row < 0 {
                model.takeKeys()
                return model.pickNone()
            }
            if keys.contains(.command) {
                model.toggle(at(row))
            } else if keys.contains(.shift) {
                model.pickThrough(at(row))
            } else {
                model.click(at(row))
            }
        }

        /// A double-click on it.
        func open(row: Int) {
            guard row >= 0 else { return }
            model.open(at(row))
        }

        func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
            guard let r = model.row(at(row)) else { return nil }
            return model.url(at(row), isFolder: r.isFolder).map { $0 as NSURL }
        }

        func menuNeedsUpdate(_ menu: NSMenu) {
            menu.removeAllItems()
            if menu === columnMenu { return fillColumnMenu() }
            rowMenu(menu, row: table.clickedRow)
        }

        /// What a right-click on this row of the table as it's drawn offers.
        func rowMenu(_ menu: NSMenu, row: Int) {
            menu.removeAllItems()
            if row >= 0 { BrowseMenu.fill(menu, at(row), model) } else { BrowseMenu.fillEmpty(menu, model) }
        }
    }
}
