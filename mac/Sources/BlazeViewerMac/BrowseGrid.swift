// Browse's rows as pictures (task #260): the same rows as the list, several to a line. A table once more, with a line of
// pictures in each of its rows, so only what's in sight is made here, too.

import AppKit
import SwiftUI

/// One picture with its name. It takes its own clicks, because the table around it only knows lines.
private final class BrowseTile: NSView, NSDraggingSource {
    static let name: CGFloat = 20
    static let inset: CGFloat = 5

    private let image = NSImageView()
    private let text = NSTextField(labelWithString: "")
    private let dot = NSView()
    private let check = NSImageView()
    private var row = 0
    private var folder = false
    private var pressed: NSEvent?
    weak var grid: BrowseGrid.Coordinator?

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 7
        image.imageScaling = .scaleProportionallyUpOrDown
        image.wantsLayer = true
        text.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        text.alignment = .center
        text.lineBreakMode = .byTruncatingMiddle
        dot.wantsLayer = true
        // On a photo that's orange itself, only the ring shows.
        dot.layer?.cornerRadius = 6
        dot.layer?.borderWidth = 1.5
        dot.layer?.borderColor = .white
        dot.layer?.shadowOpacity = 0.5
        dot.layer?.shadowRadius = 1.5
        dot.layer?.shadowOffset = .zero
        dot.layer?.backgroundColor = NSColor.systemOrange.cgColor
        check.image = NSImage(systemSymbolName: "checkmark.circle.fill", accessibilityDescription: "Selected")?
            .withSymbolConfiguration(
                .init(pointSize: 16, weight: .regular).applying(.init(paletteColors: [.white, .controlAccentColor])))
        for v in [image, text, dot, check] { addSubview(v) }
        setAccessibilityElement(true)
        setAccessibilityRole(.button)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    override var isFlipped: Bool { true }

    override func layout() {
        super.layout()
        let i = Self.inset
        image.frame = NSRect(x: i, y: i, width: bounds.width - 2 * i, height: bounds.height - Self.name - i)
        text.frame = NSRect(x: 2, y: bounds.height - Self.name + 2, width: bounds.width - 4, height: 16)
        dot.frame = NSRect(x: i + 5, y: i + 5, width: 12, height: 12)
        check.frame = NSRect(x: bounds.width - i - 22, y: i + 2, width: 20, height: 20)
    }

    func show(_ row: Int, _ r: BrowseRow, _ picture: NSImage?, focused: Bool, strong: Bool) {
        (self.row, folder) = (row, r.isFolder)
        image.image = picture ?? BrowseIcon.of(r)
        text.stringValue = r.name
        text.textColor = focused && strong ? .alternateSelectedControlTextColor : .labelColor
        toolTip = r.folder.isEmpty ? r.name : "\(r.folder)/\(r.name)"
        dot.isHidden = !r.here
        check.isHidden = !r.checked
        effectiveAppearance.performAsCurrentDrawingAppearance {
            let color: NSColor =
                !focused ? .clear : strong ? .selectedContentBackgroundColor : .unemphasizedSelectedContentBackgroundColor
            layer?.backgroundColor = color.cgColor
        }
        setAccessibilityLabel(r.here ? "\(r.name), in the viewer" : r.name)
    }

    // MARK: Clicks and dragging

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { false }
    override func mouseDown(with event: NSEvent) { pressed = event }

    override func mouseDragged(with event: NSEvent) {
        guard let from = pressed else { return }
        let (a, b) = (from.locationInWindow, event.locationInWindow)
        guard hypot(a.x - b.x, a.y - b.y) > 4 else { return }
        pressed = nil
        guard let url = grid?.model.url(row, isFolder: folder) else { return }
        let item = NSDraggingItem(pasteboardWriter: url as NSURL)
        item.setDraggingFrame(image.frame, contents: image.image)
        beginDraggingSession(with: [item], event: from, source: self)
    }

    override func mouseUp(with event: NSEvent) {
        guard pressed != nil else { return }
        pressed = nil
        guard bounds.contains(convert(event.locationInWindow, from: nil)) else { return }
        if event.clickCount == 2 { grid?.model.open(row) } else { grid?.model.click(row) }
    }

    override func menu(for event: NSEvent) -> NSMenu? { grid.map { BrowseMenu.of(row, $0.model) } }

    override func accessibilityPerformPress() -> Bool {
        grid?.model.click(row)
        return true
    }

    /// Only ever a copy: nothing is moved out of a folder from here.
    func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        .copy
    }
}

private final class BrowseLine: NSTableCellView {
    var tiles: [BrowseTile] = []
    var size = NSSize.zero

    override func layout() {
        super.layout()
        for (i, tile) in tiles.enumerated() {
            tile.frame = NSRect(
                x: BrowseGrid.edge + CGFloat(i) * (size.width + BrowseGrid.gap), y: 0, width: size.width, height: size.height)
        }
    }
}

struct BrowseGrid: NSViewRepresentable {
    let model: BrowseModel
    let width: CGFloat

    static let edge: CGFloat = 8
    static let gap: CGFloat = 6
    /// The narrowest a picture gets before there's one less in a line.
    static let least: CGFloat = 104

    /// How many go side by side.
    static func columns(_ width: CGFloat) -> Int { max(1, Int((width - 2 * edge + gap) / (least + gap))) }

    /// How large each is, its name included. Three to two, as most photos are.
    static func tile(_ width: CGFloat) -> NSSize {
        let n = CGFloat(columns(width))
        let w = ((width - 2 * edge - (n - 1) * gap) / n).rounded(.down)
        return NSSize(width: w, height: ((w - 2 * BrowseTile.inset) * 2 / 3).rounded() + BrowseTile.inset + BrowseTile.name)
    }

    func makeCoordinator() -> Coordinator { Coordinator(model) }
    func makeNSView(context: Context) -> NSScrollView { context.coordinator.make() }
    func updateNSView(_ view: NSScrollView, context: Context) { context.coordinator.show(model.state, width: width) }

    @MainActor
    final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate {
        let model: BrowseModel
        private let table = BrowseNSTable()
        private let scroll = NSScrollView()
        private var shown: BrowseState?
        private var width: CGFloat = 0
        private var columns = 1
        private var seen: (version: UInt64, first: Int, last: Int, pixels: Int)?

        init(_ model: BrowseModel) { self.model = model }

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
            table.setAccessibilityLabel("Files and folders")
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
            let was = shown
            shown = now
            let another = width != self.width
            if another {
                self.width = width
                columns = BrowseGrid.columns(width)
                table.rowHeight = BrowseGrid.tile(width).height
                // The arrows go by lines, so the core has to know how long they are.
                model.setGrid(true, columns: columns)
            }
            if another || was?.version != now.version { table.reloadData() } else if was != now { renew() }
            if was?.folder != now.folder {
                let top = (now.top ?? 0) / columns
                if top < table.numberOfRows { table.scrollRowToVisible(top) }
            }
            if let f = now.focus, was?.focus != f || another, f / columns < table.numberOfRows {
                table.scrollRowToVisible(f / columns)
            }
            DispatchQueue.main.async { [weak self] in self?.scrolled() }
        }

        private func renew() {
            let lines = table.rows(in: table.visibleRect)
            guard lines.length > 0 else { return }
            for line in lines.location..<min(lines.location + lines.length, table.numberOfRows) {
                if let cell = table.view(atColumn: 0, row: line, makeIfNecessary: false) as? BrowseLine { fill(cell, line) }
            }
        }

        @objc private func scrolled() {
            guard let now = shown, now.rows > 0 else { return }
            let lines = table.rows(in: table.visibleRect)
            guard lines.length > 0 else { return }
            let first = lines.location * columns
            let last = min((lines.location + lines.length) * columns, now.rows) - 1
            let pixels = Int(BrowseGrid.tile(width).width * (table.window?.backingScaleFactor ?? 2))
            guard last >= first, seen == nil || seen! != (now.version, first, last, pixels) else { return }
            seen = (now.version, first, last, pixels)
            model.inView(first, last, pixels: pixels)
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
            let rows = line * columns..<min((line + 1) * columns, now.rows)
            while cell.tiles.count < rows.count {
                let tile = BrowseTile()
                tile.grid = self
                cell.tiles.append(tile)
                cell.addSubview(tile)
            }
            while cell.tiles.count > rows.count { cell.tiles.removeLast().removeFromSuperview() }
            cell.size = BrowseGrid.tile(width)
            for (tile, row) in zip(cell.tiles, rows) {
                let r = model.row(row)
                tile.show(
                    row, r, r.isFolder ? nil : model.picture(row), focused: now.focus == row, strong: now.hasKeys)
            }
            cell.needsLayout = true
        }
    }
}
