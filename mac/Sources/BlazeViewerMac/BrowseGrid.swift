// Browse's rows as pictures (task #260): the same rows as the list, several to a line. A table once more, with a line of
// pictures in each of its rows, so only what's in sight is made here, too.

import AppKit
import SwiftUI

/// A name under its picture: over two lines if it has to, and shortened in the middle if that's not enough, as Finder does.
@MainActor
enum BrowseName {
    static let font = NSFont.systemFont(ofSize: 12)
    static let line: CGFloat = 15
    private static var kept: [String: (String, NSSize)] = [:]
    private static var width: CGFloat = 0

    static func fit(_ name: String, _ width: CGFloat) -> (text: String, size: NSSize) {
        if width != self.width || kept.count > 4000 { (kept, self.width) = ([:], width) }
        if let had = kept[name] { return had }
        var (text, size) = (name, measure(name, width))
        let letters = Array(name)
        if size.height > 2 * line + 1 {
            text = shortened(letters, width, lines: 2)
            size = measure(text, width)
        } else if size.height > line + 1, strands(letters, width) {
            // A word that's a letter or two too long for its line would leave those alone on the next one, as
            // "Waterfall.jp" and "g". It loses them in the middle instead, as the long names do.
            text = shortened(letters, width, lines: 1)
            size = measure(text, width)
        }
        kept[name] = (text, size)
        return (text, size)
    }

    /// As many letters as fit in so many lines, half of them from each end.
    private static func shortened(_ letters: [Character], _ width: CGFloat, lines: CGFloat) -> String {
        var (some, all) = (2, letters.count)
        while some + 1 < all {
            let n = (some + all) / 2
            if measure(shortened(letters, n), width).height > lines * line + 1 { all = n } else { some = n }
        }
        return shortened(letters, some)
    }

    /// Whether the second line would have only the last three letters, or fewer, of a word that was broken in the middle.
    /// A short last word after a space or a hyphen is a line of its own, and a good one.
    private static func strands(_ letters: [Character], _ width: CGFloat) -> Bool {
        guard letters.count > 6, !letters.suffix(4).contains(where: { $0.isWhitespace || $0 == "-" }) else { return false }
        return measure(String(letters.dropLast(3)), width).height <= line + 1
    }

    private static func shortened(_ letters: [Character], _ n: Int) -> String {
        String(letters.prefix((n + 1) / 2)) + "…" + String(letters.suffix(n / 2))
    }

    /// Asks a text field like the ones that show it. A sum of one's own is off by a point now and then, and then the
    /// last word is on a line that nobody sees.
    private static func measure(_ text: String, _ width: CGFloat) -> NSSize {
        field.stringValue = text
        let room = NSRect(x: 0, y: 0, width: width, height: 10_000)
        let size = field.cell?.cellSize(forBounds: room) ?? .zero
        return NSSize(width: min(size.width.rounded(.up), width), height: size.height.rounded(.up))
    }

    private static let field = makeField()

    static func makeField() -> NSTextField {
        let text = NSTextField(wrappingLabelWithString: "")
        text.font = font
        text.alignment = .center
        text.isSelectable = false
        return text
    }
}

/// One picture with its name. It takes its own clicks, because the table around it only knows lines.
final class BrowseTile: NSView, NSDraggingSource {
    /// For two lines and the space around them.
    static let name: CGFloat = 38
    static let inset: CGFloat = 6

    /// Behind the picture and behind the name of the one somebody is at.
    private let back = NSView()
    private let pill = NSView()
    private let image = NSImageView()
    private let text = BrowseName.makeField()
    /// Around the picture of the photo that's in the viewer.
    private let ring = BrowseOutline(width: 2)
    private let check = NSImageView()
    /// The photo in the viewer has an eye on its picture (`BrowseMark`): white on a dark round ground, so it shows on any
    /// photo, in the corner opposite the check.
    private let eye = NSImageView()
    private let ground = NSView()
    /// How much is in a folder, on its icon (task #365).
    private let count = BrowseCount.onIcon()
    /// How large the eye's ground is. Smaller on a small picture.
    private var eyeSide: CGFloat = 0
    /// The row this shows, of the rows it was drawn from.
    private var at = BrowseAt(row: 0, version: 0)
    private var folder = false
    private var whole = ""
    private var selected = false
    private var strong = false
    /// The item it shows.
    var item: Int { at.row }
    /// Files are dragged over it and a drop would go into this folder. It looks as a selected one does in a list that has
    /// the keys, which is Finder's sign for it.
    var dropping = false {
        didSet {
            guard dropping != oldValue else { return }
            text.textColor = dropping || selected && strong ? .alternateSelectedControlTextColor : .labelColor
            paint()
        }
    }
    /// Where the button went down, and on what. By the time it comes up, this view may show another file.
    private var pressed: (event: NSEvent, at: BrowseAt, folder: Bool)?
    weak var grid: BrowseGrid.Coordinator?

    init() {
        super.init(frame: .zero)
        for v in [back, pill] { v.wantsLayer = true }
        back.layer?.cornerRadius = 7
        pill.layer?.cornerRadius = 4
        image.imageScaling = .scaleProportionallyUpOrDown
        image.wantsLayer = true
        check.image = NSImage(systemSymbolName: "checkmark.circle.fill", accessibilityDescription: "Checked")?
            .withSymbolConfiguration(
                .init(pointSize: 16, weight: .regular).applying(.init(paletteColors: [.white, .controlAccentColor])))
        ground.wantsLayer = true
        ground.layer?.backgroundColor = NSColor.black.withAlphaComponent(0.62).cgColor
        // A hair of an edge, so it's a badge on a black photo, too.
        ground.layer?.borderWidth = 0.5
        ground.layer?.borderColor = NSColor.white.withAlphaComponent(0.45).cgColor
        ground.identifier = BrowseMark.eyeID
        eye.imageScaling = .scaleNone
        count.isHidden = true
        for v in [back, pill, image, text, ring, check, ground, eye, count] { addSubview(v) }
        // The tile says all of it: its name, what's in a folder, that it's in the viewer and that it's checked. Its parts would say it again, the picture as an
        // image without a name and the eye as "show" (task #427).
        for part in [image, text, check, eye] as [NSControl] { part.saysNothing() }
        setAccessibilityElement(true)
        setAccessibilityRole(.button)
        // A press shows or selects, as a click does. Opening is a step of its own, as a double-click is: into a folder, or a
        // film begins.
        setAccessibilityCustomActions([
            NSAccessibilityCustomAction(name: "Open") { [weak self] in self?.openIt() ?? false }
        ])
    }

    private func openIt() -> Bool {
        guard let grid else { return false }
        grid.model.open(at)
        return true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    override var isFlipped: Bool { true }

    override func layout() {
        super.layout()
        let box = NSRect(x: 0, y: 0, width: bounds.width, height: bounds.height - Self.name).insetBy(dx: Self.inset, dy: Self.inset)
        back.frame = box.insetBy(dx: 2 - Self.inset, dy: 2 - Self.inset)
        // The view is as large as the picture in it, so its corners can be round.
        let size = image.image?.size ?? box.size
        let scale = min(box.width / max(size.width, 1), box.height / max(size.height, 1))
        let (w, h) = ((size.width * scale).rounded(), (size.height * scale).rounded())
        image.frame = NSRect(x: (box.midX - w / 2).rounded(), y: (box.midY - h / 2).rounded(), width: w, height: h)
        let name = BrowseName.fit(whole, bounds.width - 8)
        text.stringValue = name.text
        let top = bounds.height - Self.name + 3
        text.frame = NSRect(x: 4, y: top, width: bounds.width - 8, height: name.size.height)
        pill.frame = NSRect(
            x: (bounds.midX - name.size.width / 2 - 2).rounded(), y: top - 1, width: name.size.width + 4, height: name.size.height + 2)
        // A hair away from the picture, in the room the tile keeps around it. So it covers nothing of the photo.
        ring.frame = image.frame.insetBy(dx: -3, dy: -3)
        ring.radius = 8
        check.frame = NSRect(x: image.frame.maxX - 22, y: image.frame.minY + 2, width: 20, height: 20)
        // The eye on the lower left. On a low picture it's smaller, or it would cover a good part of it.
        let side: CGFloat = image.frame.height < 48 ? 14 : 20
        let away: CGFloat = side < 20 ? 2 : 3
        ground.frame = NSRect(x: image.frame.minX + away, y: image.frame.maxY - side - away, width: side, height: side)
        ground.layer?.cornerRadius = side / 2
        eye.frame = ground.frame
        if side != eyeSide {
            eyeSide = side
            eye.image = browseSymbol("eye.fill", size: side < 20 ? 7 : 10, .white)
        }
        if !count.isHidden {
            // On the folder's front, which begins below its tab.
            count.font = BrowseCount.font(count.stringValue, icon: image.frame.size)
            let high = (count.font?.pointSize ?? 10) * 1.3
            count.frame = NSRect(
                x: image.frame.minX, y: (image.frame.midY + image.frame.height * 0.09 - high / 2).rounded(),
                width: image.frame.width, height: high.rounded(.up))
        }
    }

    /// `outlined`: this is the photo in the viewer, and it isn't the selection that says so.
    func show(_ at: BrowseAt, _ r: BrowseRow, _ picture: NSImage?, strong: Bool, outlined: Bool = false) {
        let selected = r.selected
        (self.at, folder) = (at, r.isFolder)
        image.image = picture ?? BrowseIcon.of(r)
        whole = r.name
        // An icon has a shape of its own.
        image.layer?.cornerRadius = picture == nil ? 0 : 5
        image.layer?.masksToBounds = picture != nil
        image.layer?.borderWidth = picture == nil ? 0 : 0.5
        text.textColor = selected && strong ? .alternateSelectedControlTextColor : .labelColor
        toolTip = r.folder.isEmpty ? r.name : "\(r.folder)/\(r.name)"
        ring.isHidden = !(outlined && BrowseMark.now == .outline)
        let marked = r.here && BrowseMark.now == .eye
        (eye.isHidden, ground.isHidden) = (!marked, !marked)
        check.isHidden = !r.checked
        // A number that isn't known draws nothing, and 0 is a number.
        let words = r.isFolder ? BrowseCount.words(r.count) : nil
        count.isHidden = words == nil
        count.stringValue = words ?? ""
        (self.selected, self.strong) = (selected, strong)
        paint()
        needsLayout = true
        setAccessibilityLabel(r.here ? "\(r.name), in the viewer" : BrowseCount.said(r.name, r.isFolder ? r.count : nil))
        // What's painted is said, too: where somebody is, and what's checked.
        setAccessibilitySelected(selected)
        setAccessibilityValue(r.checked ? "Checked" : nil)
    }

    /// While a key is held only what's painted changes, and the core isn't asked for the row: whether this is the photo
    /// in the viewer, and whether it's selected. `alone`: nothing else is.
    func follow(here: Bool, selected: Bool, alone: Bool) {
        let marked = here && BrowseMark.now == .eye
        if eye.isHidden == marked { (eye.isHidden, ground.isHidden) = (!marked, !marked) }
        let outlined = here && !(selected && alone) && BrowseMark.now == .outline
        if ring.isHidden == outlined { ring.isHidden = !outlined }
        guard selected != self.selected else { return }
        self.selected = selected
        text.textColor = selected && strong ? .alternateSelectedControlTextColor : .labelColor
        setAccessibilitySelected(selected)
        paint()
    }

    /// A layer keeps the colours it was given, so they're given again when the theme changes.
    private func paint() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            let grey = NSColor.unemphasizedSelectedContentBackgroundColor
            let accent = NSColor.selectedContentBackgroundColor
            back.layer?.backgroundColor = (dropping ? accent.withAlphaComponent(0.25) : selected ? grey : .clear).cgColor
            pill.layer?.backgroundColor = (dropping ? accent : !selected ? .clear : strong ? accent : grey).cgColor
            image.layer?.borderColor = NSColor.separatorColor.cgColor
        }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        paint()
    }

    // MARK: Clicks and dragging

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { false }
    override func mouseDown(with event: NSEvent) { pressed = (event, at, folder) }

    override func mouseDragged(with event: NSEvent) {
        guard let from = pressed else { return }
        let (a, b) = (from.event.locationInWindow, event.locationInWindow)
        guard hypot(a.x - b.x, a.y - b.y) > 4 else { return }
        pressed = nil
        guard let model = grid?.model, model.has(from.at) else { return }
        // On a tile that isn't selected the drag is about that one alone, and that's the selection then. On a selected one
        // it takes all of them. Neither changes the photo.
        if !model.row(from.at.row).selected { model.pickRows(from.at.version, [from.at.row], keep: false) }
        let items = model.picked.map { url -> NSDraggingItem in
            let item = NSDraggingItem(pasteboardWriter: url as NSURL)
            item.setDraggingFrame(image.frame, contents: image.image)
            return item
        }
        guard !items.isEmpty else { return }
        beginDraggingSession(with: items, event: from.event, source: self)
    }

    override func mouseUp(with event: NSEvent) {
        guard let from = pressed else { return }
        pressed = nil
        guard bounds.contains(convert(event.locationInWindow, from: nil)) else { return }
        guard let model = grid?.model else { return }
        TextFocus.leaveField(in: window)
        // As in the list: Command adds this one or takes it out, Shift selects through to it, and neither changes the photo.
        if event.clickCount == 2 {
            model.open(from.at)
        } else if event.modifierFlags.contains(.command) {
            model.toggle(from.at)
        } else if event.modifierFlags.contains(.shift) {
            model.pickThrough(from.at)
        } else {
            model.click(from.at)
        }
    }

    override func menu(for event: NSEvent) -> NSMenu? { grid.map { BrowseMenu.of(at, $0.model) } }

    override func accessibilityPerformPress() -> Bool {
        grid?.model.click(at)
        return true
    }

    /// Within Blaze the files may be moved into another folder. Another program gets copies only.
    func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        BrowseDrop.offers(context)
    }
}

private final class BrowseLine: NSTableCellView {
    var tiles: [BrowseTile] = []
    var lines = BrowseGrid.Lines()

    override func layout() {
        super.layout()
        for (i, tile) in tiles.enumerated() {
            tile.frame = NSRect(origin: NSPoint(x: lines.x(i), y: 0), size: lines.tile)
        }
    }
}

struct BrowseGrid: NSViewRepresentable {
    let model: BrowseModel
    let width: CGFloat

    /// Between two of them and at the edges, at least.
    static let gap: CGFloat = 6
    /// With less than this nobody could read the names.
    static let least: CGFloat = 84

    /// How many go side by side, how large each is with its name, and how much is between them. The pictures are as large as
    /// somebody has set, and what's left over goes between them, as in Finder.
    struct Lines: Equatable {
        var columns = 1
        var tile = NSSize.zero
        var gap: CGFloat = 0

        init() {}

        init(_ width: CGFloat, _ size: CGFloat) {
            let most = max(1, width - 2 * BrowseGrid.gap)
            let w = min(max(size + 2 * BrowseTile.inset, BrowseGrid.least), most)
            columns = max(1, Int((width - BrowseGrid.gap) / (w + BrowseGrid.gap)))
            // Three to two, as most photos are.
            let picture = min(size, w - 2 * BrowseTile.inset)
            tile = NSSize(width: w, height: (picture * 2 / 3).rounded() + 2 * BrowseTile.inset + BrowseTile.name)
            gap = (width - CGFloat(columns) * w) / CGFloat(columns + 1)
        }

        func x(_ i: Int) -> CGFloat { (gap + CGFloat(i) * (tile.width + gap)).rounded() }
    }

    func makeCoordinator() -> Coordinator { Coordinator(model) }
    func makeNSView(context: Context) -> NSScrollView { context.coordinator.make() }
    func updateNSView(_ view: NSScrollView, context: Context) { context.coordinator.show(model.state, width: width) }

    @MainActor
    final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate, NSMenuDelegate {
        /// A tile has a menu of its own, so this one is for the places between and below them.
        func menuNeedsUpdate(_ menu: NSMenu) {
            menu.removeAllItems()
            BrowseMenu.fillEmpty(menu, model)
        }

        let model: BrowseModel
        private let table = BrowseNSTable()
        private let scroll = NSScrollView()
        private var shown: BrowseState?
        private var lines = BrowseGrid.Lines()
        private var columns: Int { lines.columns }
        private var size: CGFloat = 0
        private let place = BrowseHold()
        private var seen: (version: UInt64, first: Int, last: Int, pixels: Int)?

        init(_ model: BrowseModel) { self.model = model }

        // MARK: A new name

        private(set) lazy var renaming = BrowseRename(model, in: table) { [unowned self] item in renamePlace(item) }

        /// Open the field for a new name on this item. `BrowseModel.beginName` is how somebody asks for it.
        /// `false`: these aren't the rows that are drawn, so not yet.
        @discardableResult func rename(_ at: BrowseAt) -> Bool {
            guard shown?.version == at.version else { return false }
            renaming.begin(at)
            return true
        }

        /// Under the picture where the name is, as wide as the tile, with the letters in the middle as the name's are.
        private func renamePlace(_ item: Int) -> BrowseRename.Place? {
            guard let now = shown, item < now.rows, columns > 0, item / columns < table.numberOfRows else { return nil }
            let bottom = table.rect(ofRow: item / columns).minY + lines.tile.height
            let frame = NSRect(x: lines.x(item % columns) + 2, y: bottom - BrowseTile.name, width: lines.tile.width - 4, height: 22)
            return .init(frame: frame, centred: true)
        }

        func make() -> NSScrollView {
            table.addTableColumn(NSTableColumn(identifier: .init("line")))
            table.headerView = nil
            table.style = .plain
            table.intercellSpacing = NSSize(width: 0, height: BrowseGrid.gap)
            table.selectionHighlightStyle = .none
            table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
            table.focusRingType = .none
            table.dataSource = self
            table.delegate = self
            // A tile takes its own press, so whatever reaches the table is on an empty place: between the tiles or below them.
            table.box = BrowseBox(
                isEmpty: { _ in true },
                touches: { [weak self] in self?.touched(by: $0) ?? [] },
                began: { [weak self] in self?.model.beginBox() },
                picked: { [weak self] rows, keep in
                    guard let self, let now = shown else { return }
                    model.pickRows(now.version, rows, keep: keep)
                },
                clicked: { [weak self] in
                    self?.model.takeKeys()
                    self?.model.pickNone()
                })
            table.setAccessibilityLabel("Files and folders")
            let menu = NSMenu()
            menu.delegate = self
            table.menu = menu
            // Where a drop would go is shown here and not by the table, which only knows whole lines.
            table.registerForDraggedTypes([.fileURL])
            table.draggingDestinationFeedbackStyle = .none
            table.dragLeft = { [weak self] in self?.aim(at: nil) }
            scroll.documentView = table
            scroll.hasVerticalScroller = true
            scroll.autohidesScrollers = true
            scroll.contentInsets = NSEdgeInsets(top: 6, left: 0, bottom: 6, right: 0)
            scroll.automaticallyAdjustsContentInsets = false
            scroll.contentView.postsBoundsChangedNotifications = true
            NotificationCenter.default.addObserver(
                self, selector: #selector(scrolled), name: NSView.boundsDidChangeNotification, object: scroll.contentView)
            return scroll
        }

        func show(_ now: BrowseState, width: CGFloat) {
            // Somebody has chosen the list, and this is shown once more before it goes. A list's state has the list's own
            // size: counted by that, the columns would be others, the core would be told, and that would turn the grid on
            // again. A view that's leaving says nothing and lays nothing out.
            guard now.grid else { return renaming.close() }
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
            // Scroll bars that are always there take their room from the pictures.
            let bar = scroll.scrollerStyle == .legacy ? NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy) : 0
            let new = BrowseGrid.Lines(width - bar, now.size)
            let another = new != lines
            let stays = now.size != size && size != 0 ? place.hold(scroll, table, focus: now.focus, columns: columns) : nil
            size = now.size
            if another {
                let before = columns
                lines = new
                // How many lines first, then how high: the table lays out the lines it knows as soon as it hears of their
                // height, and with more pictures side by side the last of those aren't there any more.
                table.noteNumberOfRowsChanged()
                table.rowHeight = lines.tile.height
                // The arrows go by lines, so the core has to know how long they are.
                if columns != before || was == nil { model.setGrid(true, columns: columns) }
            }
            if another || was?.version != now.version { table.reloadData() } else if was != now { renew() }
            if was?.folder != now.folder {
                let top = (now.top ?? 0) / columns
                if top < table.numberOfRows { table.scrollRowToVisible(top) }
            }
            if let stays {
                place.keep(stays, scroll, table, columns: columns)
            } else if let f = now.focus, was?.focus != f || another, f / columns < table.numberOfRows {
                table.scrollRowToVisible(f / columns)
            }
            place.uncover(scroll, table, line: now.focus.map { $0 / columns }, bar: model.checkedActions != nil)
            DispatchQueue.main.async { [weak self] in self?.scrolled() }
        }

        private func renew() {
            // Every line the table has made, as in the list.
            table.enumerateAvailableRowViews { [self] view, line in
                if line < table.numberOfRows, let cell = view.view(atColumn: 0) as? BrowseLine { fill(cell, line) }
            }
        }

        // MARK: Following while a key is held

        /// Between the first step of a held key and the refresh that comes when it's let go.
        private var following = false
        /// The numbers that were followed last, and when the grid was last scrolled for them.
        private var followed: BrowseModel.Follow?
        private var turned: TimeInterval = 0
        /// The time, for telling a held key from single steps. A test has its own.
        var clock: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }

        /// As the list does it (`BrowseList.Coordinator.follow`): only what's painted on the tiles in sight changes, the
        /// line with the photo, or with the selected tile while Browse has the keys, is brought into sight when it's
        /// another one, and the core is asked for no row and told nothing.
        func follow(_ numbers: BrowseModel.Follow) {
            guard let now = shown, now.grid, numbers.version == now.version, columns > 0 else { return }
            let before = followed
            followed = numbers
            following = true
            let selected = model.selectedRows
            // Every line the table has made, not only those in sight: it keeps some beyond either end.
            let (across, alone) = (columns, selected.count == 1)
            table.enumerateAvailableRowViews { view, line in
                guard let cell = view.view(atColumn: 0) as? BrowseLine else { return }
                for (i, tile) in cell.tiles.enumerated() where line * across + i < now.rows {
                    let item = line * across + i
                    tile.follow(here: item == numbers.here, selected: selected.contains(item), alone: alone)
                }
            }
            let (item, was) = now.hasKeys ? (numbers.focus, before?.focus) : (numbers.here, before?.here)
            guard let item, item != was, item / columns < table.numberOfRows else { return }
            let (time, last) = (clock(), turned)
            turned = time
            BrowseHold.bring(table.rect(ofRow: item / columns), intoSightOf: scroll, fast: time - last < BrowseHold.fastWithin) {
                table.scrollRowToVisible(item / columns)
            }
        }

        @objc private func scrolled() {
            // While a key is held the lines fly past. What's in sight is said once, when it's let go.
            guard let now = shown, now.rows > 0, !following else { return }
            let lines = table.rows(in: BrowseHold.sight(scroll))
            guard lines.length > 0 else { return }
            let first = lines.location * columns
            let last = min((lines.location + lines.length) * columns, now.rows) - 1
            place.scrolled(scroll)
            let pixels = Int(now.size * (table.window?.backingScaleFactor ?? 2))
            guard last >= first, seen == nil || seen! != (now.version, first, last, pixels) else { return }
            seen = (now.version, first, last, pixels)
            model.inView(first, last, pixels: pixels, sizes: false)
        }

        /// The items whose tiles a box in the table's coordinates touches: the picture and the name, not the room around them.
        func touched(by box: NSRect) -> IndexSet {
            guard let now = shown else { return [] }
            var items = IndexSet()
            let found = table.rows(in: box)
            guard found.length > 0 else { return items }
            for line in found.location..<found.location + found.length {
                let top = table.rect(ofRow: line).minY
                for i in 0..<columns where line * columns + i < now.rows {
                    let tile = NSRect(x: lines.x(i), y: top, width: lines.tile.width, height: lines.tile.height)
                    if tile.insetBy(dx: BrowseTile.inset, dy: BrowseTile.inset).intersects(box) {
                        items.insert(line * columns + i)
                    }
                }
            }
            return items
        }

        func numberOfRows(in tableView: NSTableView) -> Int { ((shown?.rows ?? 0) + columns - 1) / columns }
        func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool { false }

        func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
            let id = NSUserInterfaceItemIdentifier("line")
            let cell = tableView.makeView(withIdentifier: id, owner: nil) as? BrowseLine ?? BrowseLine()
            cell.identifier = id
            fill(cell, row)
            return cell
        }

        private func fill(_ cell: BrowseLine, _ line: Int) {
            guard let now = shown else { return }
            // A table may ask at any moment for a line it knew. One past the end is empty.
            let rows = min(line * columns, now.rows)..<min((line + 1) * columns, now.rows)
            while cell.tiles.count < rows.count {
                let tile = BrowseTile()
                tile.grid = self
                cell.tiles.append(tile)
                cell.addSubview(tile)
            }
            while cell.tiles.count > rows.count { cell.tiles.removeLast().removeFromSuperview() }
            cell.lines = lines
            for (tile, row) in zip(cell.tiles, rows) {
                let r = model.row(row)
                tile.show(
                    BrowseAt(row: row, version: now.version), r, r.isFolder ? nil : model.picture(row),
                    strong: now.hasKeys, outlined: r.here && now.outlines(selected: r.selected))
                tile.dropping = aim == .tile(row)
            }
            cell.needsLayout = true
        }

        // MARK: Files dropped here (task #360)

        /// What a drag is aimed at: a folder's tile, or everything, for the folder that's listed.
        enum Aim: Equatable { case tile(Int), all }
        private(set) var aim: Aim?

        private func aim(at new: Aim?) {
            // The ring is around what's in sight, and that may be another part by now.
            table.ringed = new == .all
            guard new != aim else { return }
            aim = new
            table.enumerateAvailableRowViews { view, _ in
                guard let cell = view.view(atColumn: 0) as? BrowseLine else { return }
                for tile in cell.tiles { tile.dropping = new == .tile(tile.item) }
            }
        }

        /// The item whose tile is at this point of the table.
        func item(at point: NSPoint) -> Int? {
            guard let now = shown, columns > 0 else { return nil }
            let line = table.row(at: point)
            guard line >= 0 else { return nil }
            let top = table.rect(ofRow: line).minY
            return (line * columns..<min((line + 1) * columns, now.rows)).first {
                NSRect(x: lines.x($0 % columns), y: top, width: lines.tile.width, height: lines.tile.height).contains(point)
            }
        }

        /// Where a drop at this point would go: into the folder whose tile is there, or else into the folder that's listed.
        func dropPlace(at point: NSPoint) -> (folder: String, aim: Aim)? {
            guard let now = shown else { return nil }
            if let item = item(at: point) {
                let at = BrowseAt(row: item, version: now.version)
                if let r = model.row(at), r.isFolder, !r.isArchive, let path = model.path(at) { return (path, .tile(item)) }
            }
            return model.canMakeFolder ? (now.folder, .all) : nil
        }

        private func drop(_ info: any NSDraggingInfo) -> (folder: String, aim: Aim, plan: BrowseDrop.Plan)? {
            guard let place = dropPlace(at: table.convert(info.draggingLocation, from: nil)),
                let plan = BrowseDrop.plan(
                    model, BrowseDrop.dragged(info).paths, into: place.folder, allowed: info.draggingSourceOperationMask,
                    keys: BrowseDrop.keys())
            else { return nil }
            return (place.folder, place.aim, plan)
        }

        func tableView(
            _ tableView: NSTableView, validateDrop info: any NSDraggingInfo, proposedRow row: Int,
            proposedDropOperation operation: NSTableView.DropOperation
        ) -> NSDragOperation {
            let drop = drop(info)
            aim(at: drop?.aim)
            return drop?.plan.sign ?? []
        }

        func tableView(
            _ tableView: NSTableView, acceptDrop info: any NSDraggingInfo, row: Int, dropOperation: NSTableView.DropOperation
        ) -> Bool {
            let drop = drop(info)
            aim(at: nil)
            guard let drop else { return false }
            return model.put(BrowseDrop.dragged(info).paths, into: drop.folder, drop.plan.how, ours: info.draggingSource != nil)
        }
    }
}
