// Browse's sidebar (task #260): Finder's Favorites, the folders pinned in Blaze, the drives, and the folders around the one
// that's listed. One table for all of them, as in Finder, so they scroll together.
//
// A click lists a folder, and a double-click loads it into the viewer. Folders can be dragged out of it, and onto the upper
// part to be pinned.

import AppKit
import SwiftUI

/// A line of the sidebar.
enum BrowseSideRow: Equatable {
    case head(String)
    /// The heading over the pins has a button that pins the folder that's listed.
    case pins
    case place(BrowsePlace, pinned: Bool)
    /// Its number in the tree.
    case folder(Int)
    /// The checked files, below Favorites (the owner, 2026-12-29).
    case checked(BrowseCheckedFiles)

    /// How often the rows were made. A test counts on it: a picture that arrives in the list makes none.
    @MainActor static var made = 0

    @MainActor static func all(_ model: BrowseModel) -> [BrowseSideRow] {
        made += 1
        var rows: [BrowseSideRow] = []
        let tree = (0..<model.treeCount).map(BrowseSideRow.folder)
        guard let places = model.places else { return rows + tree }
        rows.append(.head("Favorites"))
        rows += places.favorites.map { .place($0, pinned: false) }
        rows.append(.checked(model.checkedFiles))
        rows.append(.pins)
        rows += model.pins.map { path in
            let url = URL(fileURLWithPath: path, isDirectory: true)
            return .place(BrowsePlace(name: url.lastPathComponent, path: path, symbol: BrowsePlaces.symbol(url)), pinned: true)
        }
        if !places.drives.isEmpty {
            rows.append(.head("Locations"))
            rows += places.drives.map { .place($0, pinned: false) }
        }
        if !tree.isEmpty { rows.append(.head("Folders")) }
        return rows + tree
    }
}

/// The folder that's listed, as a sidebar marks it: grey, because the arrows aren't in here.
private final class BrowseSideRowView: NSTableRowView {
    override var isEmphasized: Bool { get { false } set {} }
    override func drawSelection(in dirty: NSRect) {
        NSColor.unemphasizedSelectedContentBackgroundColor.setFill()
        NSBezierPath(roundedRect: bounds.insetBy(dx: 5, dy: 0), xRadius: 6, yRadius: 6).fill()
    }

    /// Files are dragged over this folder and a drop would go into it. In the accent colour, so that it isn't taken for
    /// the grey of the folder that's listed, which the table's own sign for it was.
    override func drawDraggingDestinationFeedback(in dirty: NSRect) {
        let shape = NSBezierPath(roundedRect: bounds.insetBy(dx: 6, dy: 1), xRadius: 6, yRadius: 6)
        NSColor.controlAccentColor.withAlphaComponent(0.2).setFill()
        shape.fill()
        NSColor.controlAccentColor.setStroke()
        shape.lineWidth = 2
        shape.stroke()
    }
    override var isTargetForDropOperation: Bool {
        didSet { if isTargetForDropOperation != oldValue { needsDisplay = true } }
    }
}

private final class BrowseHeadCell: NSTableCellView {
    private let name = browseLabel(11)
    private let add = NSButton()
    private var pressed: (() -> Void)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        name.font = .systemFont(ofSize: 11, weight: .semibold)
        name.textColor = .secondaryLabelColor
        add.isBordered = false
        add.image = browseSymbol("plus", size: 11, .secondaryLabelColor)
        add.target = self
        add.action = #selector(press)
        add.refusesFirstResponder = true
        add.translatesAutoresizingMaskIntoConstraints = false
        for v in [name, add] { addSubview(v) }
        NSLayoutConstraint.activate([
            name.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            name.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -4),
            add.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
            add.centerYAnchor.constraint(equalTo: name.centerYAnchor),
            add.widthAnchor.constraint(equalToConstant: 20),
            add.heightAnchor.constraint(equalToConstant: 20),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    /// `pin`: the folder that the button would pin, and what it does then.
    func show(_ title: String, pin: (name: String, how: () -> Void)? = nil, button: Bool = false) {
        name.stringValue = title
        add.isHidden = !button
        add.isEnabled = pin != nil
        let words = pin.map { "Pin “\($0.name)”" } ?? "This folder is pinned already"
        add.toolTip = words
        add.setAccessibilityLabel(words)
        pressed = pin?.how
    }

    @objc private func press() { pressed?() }
}

final class BrowseFolderCell: NSTableCellView {
    private let arrow = NSButton()
    private let busy = NSProgressIndicator()
    private let icon = NSImageView()
    private let name = browseLabel()
    private var indent: NSLayoutConstraint?
    private var nameEnd: NSLayoutConstraint?
    private var toggled: (() -> Void)?
    /// The x of the row for the files viewed together. It's there only under the pointer, as the owner chose it.
    let close = NSButton()
    private var closed: (() -> Void)?
    private var area: NSTrackingArea?
    var pointed = false { didSet { showEnd() } }
    /// The viewer is in this folder: the eye that marks the photo in the list, small, at the row's end (the owner,
    /// 2026-12-29, who missed in Browse what the old Folders panel showed).
    private let eye = NSImageView()
    private var eyed = false
    /// How many there are, for the checked files. The x takes its place under the pointer.
    private let number = browseLabel(11)

    /// The end of the row has room for one thing: the x while the pointer is there, or else the eye.
    private func showEnd() {
        close.isHidden = !(pointed && closed != nil)
        eye.isHidden = !(eyed && close.isHidden)
        number.isHidden = number.stringValue.isEmpty || !close.isHidden
        nameEnd?.constant = closed != nil || eyed ? -28 : -4
    }

    override var backgroundStyle: NSView.BackgroundStyle {
        didSet { eye.contentTintColor = backgroundStyle == .emphasized ? .alternateSelectedControlTextColor : .labelColor }
    }

    override init(frame: NSRect) {
        super.init(frame: frame)
        arrow.isBordered = false
        arrow.imagePosition = .imageOnly
        arrow.target = self
        arrow.action = #selector(press)
        arrow.refusesFirstResponder = true
        close.isBordered = false
        close.imagePosition = .imageOnly
        close.image = browseSymbol("xmark", size: 9, .secondaryLabelColor)
        close.target = self
        close.action = #selector(pressClose)
        close.refusesFirstResponder = true
        close.isHidden = true
        close.translatesAutoresizingMaskIntoConstraints = false
        addSubview(close)
        eye.image = NSImage(systemSymbolName: "eye.fill", accessibilityDescription: "In the viewer")?
            .withSymbolConfiguration(.init(pointSize: 10, weight: .regular))
        eye.contentTintColor = .labelColor
        eye.identifier = BrowseMark.eyeID
        eye.isHidden = true
        eye.translatesAutoresizingMaskIntoConstraints = false
        addSubview(eye)
        number.textColor = .secondaryLabelColor
        number.font = .monospacedDigitSystemFont(ofSize: 11, weight: .regular)
        number.alignment = .right
        number.isHidden = true
        number.translatesAutoresizingMaskIntoConstraints = false
        number.setContentCompressionResistancePriority(.required, for: .horizontal)
        addSubview(number)
        busy.style = .spinning
        busy.controlSize = .small
        busy.isDisplayedWhenStopped = false
        for v in [arrow, busy, icon] { v.translatesAutoresizingMaskIntoConstraints = false }
        for v in [arrow, busy, icon, name] { addSubview(v) }
        textField = name
        let indent = arrow.leadingAnchor.constraint(equalTo: leadingAnchor)
        self.indent = indent
        let nameEnd = name.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4)
        self.nameEnd = nameEnd
        NSLayoutConstraint.activate([
            indent,
            nameEnd,
            close.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
            close.centerYAnchor.constraint(equalTo: centerYAnchor),
            close.widthAnchor.constraint(equalToConstant: 18),
            close.heightAnchor.constraint(equalToConstant: 18),
            number.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -11),
            number.centerYAnchor.constraint(equalTo: centerYAnchor),
            eye.centerXAnchor.constraint(equalTo: close.centerXAnchor),
            eye.centerYAnchor.constraint(equalTo: centerYAnchor),
            arrow.widthAnchor.constraint(equalToConstant: 16),
            arrow.heightAnchor.constraint(equalToConstant: 20),
            arrow.centerYAnchor.constraint(equalTo: centerYAnchor),
            busy.centerXAnchor.constraint(equalTo: arrow.centerXAnchor),
            busy.centerYAnchor.constraint(equalTo: centerYAnchor),
            busy.widthAnchor.constraint(equalToConstant: 12),
            busy.heightAnchor.constraint(equalToConstant: 12),
            icon.leadingAnchor.constraint(equalTo: arrow.trailingAnchor, constant: 2),
            icon.widthAnchor.constraint(equalToConstant: 18),
            icon.heightAnchor.constraint(equalToConstant: 18),
            icon.centerYAnchor.constraint(equalTo: centerYAnchor),
            name.leadingAnchor.constraint(equalTo: icon.trailingAnchor, constant: 5),
            name.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let area { removeTrackingArea(area) }
        let new = NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self)
        addTrackingArea(new)
        area = new
    }
    override func mouseEntered(with event: NSEvent) { pointed = true }
    override func mouseExited(with event: NSEvent) { pointed = false }

    /// Only the row for the files viewed together has an x.
    private func closes(_ how: (() -> Void)?, help: String = "", eye: Bool, number: String = "") {
        (closed, eyed) = (how, eye)
        self.number.stringValue = number
        // A view that's shown again was told of a pointer that may be long gone, or never of one that's there.
        let under = window.map { $0.isVisible && bounds.contains(convert($0.mouseLocationOutsideOfEventStream, from: nil)) }
        pointed = how != nil && under == true
        close.toolTip = help
        close.setAccessibilityLabel(help)
        showEnd()
        // The x is only there under the pointer, so the row says it, too.
        setAccessibilityCustomActions(
            how.map { how in [NSAccessibilityCustomAction(name: help) { how(); return true }] } ?? [])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    func show(_ row: BrowseTreeRow, eye: Bool = false, toggled: @escaping () -> Void) {
        self.toggled = toggled
        closes(nil, eye: eye && !row.isUp)
        name.stringValue = row.name
        name.textColor = row.isUp ? .secondaryLabelColor : .labelColor
        // Deep down there'd be no room left for the names.
        indent?.constant = 8 + CGFloat(min(row.depth, 8)) * 13
        toolTip = row.isUp ? "Show \(row.name) in the tree" : row.path
        icon.image = row.isUp ? browseSymbol("arrow.up.left", size: 13, .secondaryLabelColor)
            : row.isArchive ? BrowseIcon.archive(row.name) : BrowseIcon.folder
        let opens = row.hasChildren && !row.loading
        arrow.isHidden = !opens
        arrow.image = browseSymbol(row.expanded ? "chevron.down" : "chevron.right", size: 9, .secondaryLabelColor)
        arrow.setAccessibilityLabel(row.expanded ? "Collapse \(row.name)" : "Expand \(row.name)")
        if row.loading { busy.startAnimation(nil) } else { busy.stopAnimation(nil) }
    }

    /// One of Finder's, a pin or a drive, with a line symbol in the accent colour as in Finder.
    func show(_ place: BrowsePlace) {
        toggled = nil
        closes(nil, eye: false)
        name.stringValue = place.name
        name.textColor = .labelColor
        indent?.constant = -6
        toolTip = place.path
        icon.image = browseSymbol(place.symbol, size: 14, .controlAccentColor)
        arrow.isHidden = true
        busy.stopAnimation(nil)
    }

    /// The checked files. Its x takes all checks away, and Undo brings them back.
    func show(_ checked: BrowseCheckedFiles, close: @escaping () -> Void) {
        toggled = nil
        let none = checked.count == 0
        closes(none ? nil : close, help: "Uncheck All", eye: false, number: none ? "" : checked.count.formatted())
        name.stringValue = "Checked"
        name.textColor = .labelColor
        indent?.constant = -6
        toolTip = "All files you've checked, in any folder"
        icon.image = browseSymbol("checkmark.circle", size: 14, .controlAccentColor)
        arrow.isHidden = true
        busy.stopAnimation(nil)
        setAccessibilityLabel(none ? "Checked" : "Checked, \(checked.count.formatted())")
    }

    @objc private func press() { toggled?() }
    @objc private func pressClose() { closed?() }
}

/// Its top edge can move without what's in it.
final class BrowseSideScroll: NSScrollView {
    private var by: CGFloat = 0

    /// With the next change of its height, which comes with this one in the same turn. From the very top it stays there: whoever is there sees the beginning.
    func keepsInPlace(_ by: CGFloat) {
        guard contentView.bounds.minY > 0 else { return }
        self.by = by
        DispatchQueue.main.async { [weak self] in self?.by = 0 }
    }

    override func setFrameSize(_ size: NSSize) {
        let changes = size.height != frame.height
        let y = contentView.bounds.minY
        super.setFrameSize(size)
        guard changes, by != 0, let document = documentView else { return }
        let most = max(0, document.frame.height - contentView.bounds.height)
        contentView.scroll(to: NSPoint(x: contentView.bounds.minX, y: min(max(0, y + by), most)))
        reflectScrolledClipView(contentView)
        by = 0
    }
}

struct BrowseSidebar: NSViewRepresentable {
    let model: BrowseModel
    /// Read here, so that SwiftUI comes back when they change.
    let pins: [String]
    let places: [[BrowsePlace]]

    init(model: BrowseModel) {
        self.model = model
        pins = model.pins
        places = [model.places?.favorites ?? [], model.places?.drives ?? []]
    }

    /// What Back says while Browse lists files that are viewed together.
    static func backHelp(_ viewing: BrowseViewing) -> String { viewing.from.isEmpty ? "Back" : "Back to \(viewing.from)" }

    func makeCoordinator() -> Coordinator { Coordinator(model) }
    func makeNSView(context: Context) -> NSScrollView { context.coordinator.make() }
    func updateNSView(_ view: NSScrollView, context: Context) { context.coordinator.show(model.state) }
    static func dismantleNSView(_ view: NSScrollView, coordinator: Coordinator) { coordinator.leave() }

    @MainActor
    final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate, NSMenuDelegate {
        private let model: BrowseModel
        private let table = BrowseNSTable()
        private(set) var rows: [BrowseSideRow] = []
        /// What the rows are made from. It's compared before anything is made: a picture that arrives in the list changes
        /// none of it, and pictures arrive by the hundred.
        private struct From: Equatable {
            var tree: UInt64
            var above: String
            var pins: [String]
            var places: [[BrowsePlace]]
            /// The eye isn't in the tree then.
            var viewing: Bool
            var checked: BrowseCheckedFiles
            var eye: String
        }
        private var from: From?
        private var folder: String?
        /// The last one that isn't this one.
        private var before: String?
        /// The folder that's listed has no row in the tree yet. When it has one, it's scrolled to.
        private var awaited = false

        init(_ model: BrowseModel) { self.model = model }

        func make() -> NSScrollView {
            table.addTableColumn(NSTableColumn(identifier: .init("folder")))
            table.headerView = nil
            table.style = .plain
            table.rowHeight = 26
            table.intercellSpacing = .zero
            table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
            table.allowsMultipleSelection = true // a folder can be a favorite and in the tree
            table.allowsTypeSelect = false
            table.focusRingType = .none
            table.backgroundColor = .clear
            table.dataSource = self
            table.delegate = self
            table.target = self
            table.action = #selector(clicked)
            table.doubleAction = #selector(doubleClicked)
            table.setDraggingSourceOperationMask(.copy, forLocal: true)
            table.setDraggingSourceOperationMask(.copy, forLocal: false)
            table.registerForDraggedTypes([.fileURL])
            table.setAccessibilityLabel("Sidebar")
            let menu = NSMenu()
            menu.delegate = self
            table.menu = menu
            let scroll = BrowseSideScroll()
            scroll.documentView = table
            scroll.drawsBackground = false
            scroll.hasVerticalScroller = true
            scroll.autohidesScrollers = true
            return scroll
        }

        /// The sidebar goes away, hidden by View > Hide Sidebar or with Browse. Where it was is kept for when it's back.
        func leave() {
            guard let scroll = table.enclosingScrollView, let folder else { return }
            model.sidebarLeft = (folder, scroll.contentView.bounds.minY)
        }

        func show(_ now: BrowseState) {
            let new = From(
                tree: now.tree, above: now.above, pins: model.pins,
                places: [model.places?.favorites ?? [], model.places?.drives ?? []], viewing: model.viewing != nil,
                checked: model.checkedFiles, eye: model.eyeInTree)
            let (other, moved) = (new != from, folder != now.folder)
            guard other || moved else { return }
            // The row of what's viewed together comes above the part that scrolls, or it goes. What somebody sees there stays where it is.
            if let from, from.viewing != new.viewing, let scroll = table.enclosingScrollView as? BrowseSideScroll {
                scroll.keepsInPlace(new.viewing ? BrowseViewingRow.height + 1 : -BrowseViewingRow.height - 1)
            }
            if other { (from, rows) = (new, BrowseSideRow.all(model)) }
            if moved {
                // Back from what's viewed together to the folder from before: whoever has scrolled here meanwhile stays there.
                awaited = !now.folder.isEmpty && now.folder != before
                if let folder, !folder.isEmpty { before = folder }
                folder = now.folder
            }
            table.reloadData()
            let here = IndexSet(rows.indices.filter { isHere(rows[$0], now.folder) })
            table.selectRowIndexes(here, byExtendingSelection: false)
            // The tree's row can come later than the folder itself, because those above it are read first. The tree says
            // when it has it, with another version.
            let inTree = here.last { if case .folder = rows[$0] { true } else { false } }
            // Back after it was hidden, with the same folder listed: where it was left, and not scrolled to the folder,
            // which looked broken with Favorites gone off the top.
            if let left = model.sidebarLeft, let scroll = table.enclosingScrollView {
                model.sidebarLeft = nil
                if left.folder == now.folder {
                    scroll.layoutSubtreeIfNeeded()
                    let most = max(table.frame.height - scroll.contentView.bounds.height, 0)
                    scroll.contentView.scroll(to: NSPoint(x: 0, y: min(left.y, most)))
                    scroll.reflectScrolledClipView(scroll.contentView)
                    awaited = false
                }
            }
            if awaited, let inTree {
                // Nobody who has clicked a favorite wants the list to run away from under the pointer.
                if here.count == 1 { table.scrollRowToVisible(inTree) }
                awaited = false
            }
        }

        private func isHere(_ row: BrowseSideRow, _ folder: String) -> Bool {
            switch row {
            case .folder(let i): model.treeRow(i).here
            case .place(let place, _): place.path == folder
            case .checked(let checked): checked.here
            case .head, .pins: false
            }
        }

        // MARK: Rows

        func numberOfRows(in tableView: NSTableView) -> Int { rows.count }
        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? { BrowseSideRowView() }

        func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
            switch rows[row] {
            case .head, .pins: row == 0 ? 24 : 32
            case .place, .folder, .checked: 26
            }
        }

        func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
            switch rows[row] {
            case .head(let title):
                let cell: BrowseHeadCell = made("head")
                cell.show(title)
                return cell
            case .pins:
                let cell: BrowseHeadCell = made("head")
                let folder = model.state.folder
                let new = !folder.isEmpty && !model.pins.contains(folder)
                let name = (folder as NSString).lastPathComponent
                cell.show("Pinned", pin: new ? (name, { [model] in model.pin(folder) }) : nil, button: true)
                return cell
            case .place(let place, _):
                let cell: BrowseFolderCell = made("folder")
                cell.show(place)
                return cell
            case .folder(let i):
                let cell: BrowseFolderCell = made("folder")
                let r = model.treeRow(i)
                // Among files viewed together the eye is at their row.
                let eye = model.viewing == nil && !model.eyeInTree.isEmpty && r.path == model.eyeInTree
                cell.show(r, eye: eye) { [model] in model.toggleTree(r) }
                return cell
            case .checked(let checked):
                let cell: BrowseFolderCell = made("checked") // one of its own, since only this one has a label to be read out
                cell.show(checked) { [model] in model.uncheckAll() }
                return cell
            }
        }

        private func made<Cell: NSView>(_ id: String) -> Cell {
            let id = NSUserInterfaceItemIdentifier(id)
            let cell = table.makeView(withIdentifier: id, owner: nil) as? Cell ?? Cell()
            cell.identifier = id
            return cell
        }

        /// The folder that's listed is the one that's marked, and the core says when it's another.
        func tableView(
            _ tableView: NSTableView, selectionIndexesForProposedSelection proposed: IndexSet
        ) -> IndexSet { tableView.selectedRowIndexes }

        // MARK: Clicks

        private var pointedAt: BrowseSideRow? { rows.indices.contains(table.clickedRow) ? rows[table.clickedRow] : nil }

        @objc private func clicked() {
            TextFocus.leaveField(in: table.window)
            switch pointedAt {
            case .folder(let i): model.clickTree(model.treeRow(i))
            case .place(let place, _): model.goTo(place.path)
            case .checked: model.showChecked()
            case .head, .pins, nil: model.takeKeys()
            }
        }

        @objc private func doubleClicked() {
            switch pointedAt {
            case .folder(let i): model.openTree(model.treeRow(i))
            case .place(let place, _): model.openPlace(place.path)
            case .head, .pins, .checked, nil: break
            }
        }

        func menuNeedsUpdate(_ menu: NSMenu) {
            menu.removeAllItems()
            if case .checked(let checked) = pointedAt, checked.count > 0 {
                menu.addItem(BrowseMenu.item("Uncheck All") { [model] in model.uncheckAll() })
            }
            guard let row = pointedAt, let path = path(row) else { return }
            menu.addItem(BrowseMenu.item("View Folder") { [model] in model.openPlace(path) })
            BrowseMenu.place(menu, URL(fileURLWithPath: path, isDirectory: true), isFolder: true, model)
        }

        private func path(_ row: BrowseSideRow) -> String? {
            let path = switch row {
            case .folder(let i): model.treeRow(i).path
            case .place(let place, _): place.path
            case .head, .pins, .checked: ""
            }
            return path.isEmpty ? nil : path
        }

        // MARK: Dragging

        func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
            path(rows[row]).map { URL(fileURLWithPath: $0, isDirectory: true) as NSURL }
        }

        /// Where a folder that's dropped above `row` would be pinned. `nil` in the tree, or a drag that ends where it began
        /// would pin something.
        func pinPlace(_ row: Int) -> Int? {
            guard let head = rows.firstIndex(of: .pins) else { return nil }
            let tree = rows.firstIndex(of: .head("Folders")) ?? rows.count
            guard row <= tree else { return nil }
            return min(max(row - head - 1, 0), model.pins.count)
        }

        /// What a drop here does: the files go into the folder of a row (task #360), or a folder is pinned.
        enum Drop: Equatable {
            case put(folder: String, row: Int, plan: BrowseDrop.Plan)
            case pin(Int)
        }

        /// On a row that's a folder, whatever is dragged goes into it: a folder in the tree, a pin, a favorite or a
        /// drive. Between two rows above the tree a folder is pinned, as before, and so it is wherever it can't be put.
        /// A drag of the sidebar's own rows only ever pins: nobody moves a folder by a slip of the hand in the tree.
        func drop(_ info: any NSDraggingInfo, proposed row: Int, _ operation: NSTableView.DropOperation) -> Drop? {
            let dragged = BrowseDrop.dragged(info)
            let own = (info.draggingSource as AnyObject?) === table
            let over = table.row(at: table.convert(info.draggingLocation, from: nil))
            let between = operation == .above && pinPlace(row) != nil && !dragged.folders.isEmpty
            if !own, !between, over >= 0, over < rows.count, let folder = path(rows[over]),
                let plan = BrowseDrop.plan(
                    model, dragged.paths, into: folder, allowed: info.draggingSourceOperationMask, keys: BrowseDrop.keys())
            {
                return .put(folder: folder, row: over, plan: plan)
            }
            guard let place = pinPlace(row), !dragged.folders.isEmpty else { return nil }
            return .pin(place)
        }

        func tableView(
            _ tableView: NSTableView, validateDrop info: any NSDraggingInfo, proposedRow row: Int,
            proposedDropOperation operation: NSTableView.DropOperation
        ) -> NSDragOperation {
            switch drop(info, proposed: row, operation) {
            case .put(_, let over, let plan):
                tableView.setDropRow(over, dropOperation: .on)
                return plan.sign
            case .pin(let place):
                guard let head = rows.firstIndex(of: .pins) else { return [] }
                tableView.setDropRow(head + 1 + place, dropOperation: .above)
                return .copy
            case nil:
                return []
            }
        }

        func tableView(
            _ tableView: NSTableView, acceptDrop info: any NSDraggingInfo, row: Int, dropOperation: NSTableView.DropOperation
        ) -> Bool {
            switch drop(info, proposed: row, dropOperation) {
            case .put(let folder, _, let plan):
                return model.put(BrowseDrop.dragged(info).paths, into: folder, plan.how, ours: info.draggingSource != nil)
            case .pin(var place):
                for folder in BrowseDrop.dragged(info).folders {
                    model.pin(folder, at: place)
                    place = (model.pins.firstIndex(of: folder) ?? place) + 1
                }
                return true
            case nil:
                return false
            }
        }
    }
}
