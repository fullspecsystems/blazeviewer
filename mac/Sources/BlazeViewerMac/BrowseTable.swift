// Browse's list and its tree (task #260), as the Mac's own tables: what's in sight is all that's made, however many
// files there are, the columns can be sorted and resized, and a row can be dragged to the photo, to Finder or anywhere else.
//
// The tables never have the keyboard. Keys go through the app's one monitor to the core, which knows what each of them
// means here, on every system. So the tables draw the row the core says it's at.

import AppKit
import SwiftUI
import UniformTypeIdentifiers

/// A table that leaves the keyboard alone and shows its row as strongly as if it had it, when the keys are Browse's.
final class BrowseNSTable: NSTableView {
    var strong = false {
        didSet { if strong != oldValue { enumerateAvailableRowViews { row, _ in row.isEmphasized = strong } } }
    }
    override var acceptsFirstResponder: Bool { false }
    override var needsPanelToBecomeKey: Bool { false }
}

private final class BrowseRowView: NSTableRowView {
    /// The table never has the keyboard, so AppKit always says no. What's in the row hears it from AppKit all the same.
    override var isEmphasized: Bool {
        get { super.isEmphasized }
        set { super.isEmphasized = (superview as? BrowseNSTable)?.strong ?? false }
    }

    override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        isEmphasized = false // the table knows better
    }
}

/// The folder that's listed, as a sidebar marks it: grey, because the arrows aren't in the tree.
private final class BrowseFolderRowView: NSTableRowView {
    override var isEmphasized: Bool { get { false } set {} }
    override func drawSelection(in dirty: NSRect) {
        NSColor.unemphasizedSelectedContentBackgroundColor.setFill()
        NSBezierPath(roundedRect: bounds.insetBy(dx: 5, dy: 0), xRadius: 6, yRadius: 6).fill()
    }
}

@MainActor private func symbol(_ name: String, size: CGFloat, _ color: NSColor) -> NSImage? {
    let how = NSImage.SymbolConfiguration(pointSize: size, weight: .regular)
        .applying(NSImage.SymbolConfiguration(hierarchicalColor: color))
    return NSImage(systemSymbolName: name, accessibilityDescription: nil)?.withSymbolConfiguration(how)
}

@MainActor private func label(_ size: CGFloat = NSFont.systemFontSize) -> NSTextField {
    let text = NSTextField(labelWithString: "")
    text.font = .systemFont(ofSize: size)
    text.lineBreakMode = .byTruncatingMiddle
    text.cell?.truncatesLastVisibleLine = true
    text.translatesAutoresizingMaskIntoConstraints = false
    text.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    return text
}

/// What Finder shows for a file whose picture isn't there, by its name alone. Kept, because AppKit looks it up each time.
@MainActor
enum BrowseIcon {
    private static var kept: [String: NSImage] = [:]

    /// The system's own, so it's Finder's folder on every macOS.
    static let folder = NSWorkspace.shared.icon(for: .folder)

    static func of(_ row: BrowseRow) -> NSImage {
        let ending = row.isFolder ? "/" : (row.name as NSString).pathExtension.lowercased()
        if let had = kept[ending] { return had }
        let type = row.isFolder ? .folder : UTType(filenameExtension: ending) ?? .data
        let icon = NSWorkspace.shared.icon(for: type)
        kept[ending] = icon
        return icon
    }

    private static var kinds: [String: String] = [:]

    /// "JPEG image", in the Mac's own words.
    static func kind(_ row: BrowseRow) -> String {
        if row.isFolder { return UTType.folder.localizedDescription?.localizedCapitalized ?? "Folder" }
        let ending = (row.name as NSString).pathExtension.lowercased()
        if let had = kinds[ending] { return had }
        let words = UTType(filenameExtension: ending)?.localizedDescription ?? (ending.isEmpty ? "" : ending.uppercased())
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

    static func of(_ row: Int, _ model: BrowseModel) -> NSMenu {
        let menu = NSMenu()
        fill(menu, row, model)
        return menu
    }

    static func fill(_ menu: NSMenu, _ row: Int, _ model: BrowseModel) {
        let r = model.row(row)
        func add(_ title: String, _ what: @escaping () -> Void) {
            let target = BrowseMenu(what)
            let item = NSMenuItem(title: title, action: #selector(choose), keyEquivalent: "")
            item.target = target
            item.representedObject = target // a menu item doesn't hold on to its target
            menu.addItem(item)
        }
        add("Open") { model.open(row) }
        if r.isFolder { add("View Folder") { model.viewFolder(row) } }
        guard let url = model.url(row, isFolder: r.isFolder) else { return }
        menu.addItem(.separator())
        add("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([url]) }
        add("Copy Path") {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(url.path, forType: .string)
        }
    }
}

// MARK: - The list

/// The first column: the small picture, the name, a dot at the one on screen, and a check.
private final class BrowseNameCell: NSTableCellView {
    static let picture = NSSize(width: 44, height: 30)
    private let image = NSImageView()
    private let name = label()
    private let dot = NSView()
    private let check = NSImageView()
    private var file = ""

    override init(frame: NSRect) {
        super.init(frame: frame)
        image.imageScaling = .scaleProportionallyUpOrDown
        image.wantsLayer = true
        image.layer?.cornerRadius = 3
        image.layer?.masksToBounds = true
        dot.wantsLayer = true
        dot.layer?.cornerRadius = 4
        for v in [image, dot, check] { v.translatesAutoresizingMaskIntoConstraints = false }
        // A sign that isn't there takes no room from the name.
        let line = NSStackView(views: [name, dot, check])
        line.spacing = 5
        line.detachesHiddenViews = true
        line.translatesAutoresizingMaskIntoConstraints = false
        for v in [image, line] { addSubview(v) }
        textField = name
        NSLayoutConstraint.activate([
            image.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 2),
            image.centerYAnchor.constraint(equalTo: centerYAnchor),
            image.widthAnchor.constraint(equalToConstant: Self.picture.width),
            image.heightAnchor.constraint(equalToConstant: Self.picture.height),
            line.leadingAnchor.constraint(equalTo: image.trailingAnchor, constant: 9),
            line.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor, constant: -2),
            line.centerYAnchor.constraint(equalTo: centerYAnchor),
            dot.widthAnchor.constraint(equalToConstant: 8),
            dot.heightAnchor.constraint(equalToConstant: 8),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    func show(_ row: BrowseRow, _ picture: NSImage?) {
        name.stringValue = row.name
        toolTip = row.folder.isEmpty ? row.name : "\(row.folder)/\(row.name)"
        dot.isHidden = !row.here
        check.isHidden = !row.checked
        setAccessibilityLabel(row.here ? "\(row.name), in the viewer" : row.name)
        image.image = picture ?? BrowseIcon.of(row)
        paint()
    }

    private func paint() {
        let strong = backgroundStyle == .emphasized
        dot.layer?.backgroundColor = (strong ? NSColor.white : NSColor.systemOrange).cgColor
        let colours: [NSColor] = strong ? [.controlAccentColor, .white] : [.white, .controlAccentColor]
        check.image = NSImage(systemSymbolName: "checkmark.circle.fill", accessibilityDescription: "Selected")?
            .withSymbolConfiguration(.init(pointSize: 14, weight: .regular).applying(.init(paletteColors: colours)))
    }

    override var backgroundStyle: NSView.BackgroundStyle { didSet { paint() } }
}

private final class BrowseTextCell: NSTableCellView {
    private let text = label()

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
            case name, modified, size, kind
            var title: String {
                switch self {
                case .name: "Name"
                case .modified: "Date Modified"
                case .size: "Size"
                case .kind: "Kind"
                }
            }
            /// The core's number for this order.
            var order: Int {
                switch self {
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
        private var seen: (version: UInt64, first: Int, last: Int)?
        /// Setting the table to what the core says isn't somebody sorting it.
        private var telling = false

        init(_ model: BrowseModel) { self.model = model }

        func make() -> NSScrollView {
            for c in Column.allCases {
                let column = NSTableColumn(identifier: c.id)
                column.title = c.title
                // As in Finder: names and kinds from A on, the newest and the largest first.
                column.sortDescriptorPrototype = NSSortDescriptor(key: c.rawValue, ascending: c == .name || c == .kind)
                switch c {
                case .name: (column.minWidth, column.width) = (110, 220)
                case .modified: (column.minWidth, column.width, column.maxWidth) = (92, 96, 220)
                case .size: (column.minWidth, column.width, column.maxWidth) = (62, 70, 110)
                case .kind: (column.minWidth, column.width, column.maxWidth) = (80, 110, 220)
                }
                table.addTableColumn(column)
            }
            table.columnAutoresizingStyle = .firstColumnOnlyAutoresizingStyle
            table.allowsColumnReordering = false
            table.style = .inset
            table.rowHeight = 36
            table.intercellSpacing = NSSize(width: 6, height: 0)
            table.usesAlternatingRowBackgroundColors = true // Finder's stripes
            table.allowsMultipleSelection = false
            table.allowsEmptySelection = true
            table.allowsTypeSelect = false
            table.focusRingType = .none
            table.dataSource = self
            table.delegate = self
            table.target = self
            table.action = #selector(clicked)
            table.doubleAction = #selector(doubleClicked)
            table.setDraggingSourceOperationMask(.copy, forLocal: true)
            table.setDraggingSourceOperationMask(.copy, forLocal: false)
            table.setAccessibilityLabel("Files and folders")
            let menu = NSMenu()
            menu.delegate = self
            table.menu = menu
            columnMenu.delegate = self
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
            let was = shown
            shown = now
            table.strong = now.hasKeys
            // A narrow list says less, and the names stay readable.
            if width != self.width { fit(to: width) }
            tellOrder(now)
            if was?.version != now.version {
                table.reloadData()
            } else if was != now {
                renew()
            }
            let focus = now.focus.map { IndexSet(integer: $0) } ?? IndexSet()
            if table.selectedRowIndexes != focus {
                table.selectRowIndexes(focus, byExtendingSelection: false)
            }
            if was?.folder != now.folder || (was?.filter != now.filter && was?.version != now.version) {
                // Somewhere else: where somebody was, or at the top.
                let top = was?.folder != now.folder ? now.top ?? 0 : 0
                if top < now.rows { scroll(to: top) }
                if let f = now.focus { table.scrollRowToVisible(f) }
            } else if let f = now.focus, was?.focus != f || was?.version != now.version && was?.focus != nil {
                table.scrollRowToVisible(f)
            }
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
            for c in Column.allCases where c != .name {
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
        }

        /// A narrow list says less, and the names get what's left over.
        private func fit(to width: CGFloat) {
            self.width = width
            // The first one leaves the names this much, and those after it more.
            var (taken, least): (CGFloat, CGFloat) = (0, 150)
            var fits: Set<Column> = [.name]
            for c in chosen {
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

        private func scroll(to row: Int) {
            let y = table.rect(ofRow: row).minY - (row == 0 ? scroll.contentView.contentInsets.top : 0)
            scroll.contentView.scroll(to: NSPoint(x: 0, y: y))
            scroll.reflectScrolledClipView(scroll.contentView)
        }

        private func tellOrder(_ now: BrowseState) {
            let by = Column.allCases.first { $0.order == now.sortBy }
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

        /// The rows in sight say it again: a picture has come, or another photo is on screen.
        private func renew() {
            let rows = table.rows(in: table.visibleRect)
            guard rows.length > 0 else { return }
            for row in rows.location..<min(rows.location + rows.length, table.numberOfRows) {
                for (i, column) in table.tableColumns.enumerated() {
                    guard let cell = table.view(atColumn: i, row: row, makeIfNecessary: false) else { continue }
                    fill(cell, column, row)
                }
            }
        }

        @objc private func scrolled() {
            guard let now = shown, now.rows > 0 else { return }
            let rows = table.rows(in: table.visibleRect)
            guard rows.length > 0 else { return }
            let (first, last) = (rows.location, min(rows.location + rows.length, now.rows) - 1)
            guard last >= first, seen == nil || seen! != (now.version, first, last) else { return }
            seen = (now.version, first, last)
            let scale = table.window?.backingScaleFactor ?? 2
            model.inView(first, last, pixels: Int(BrowseNameCell.picture.width * scale))
        }

        // MARK: Rows

        func numberOfRows(in tableView: NSTableView) -> Int { shown?.rows ?? 0 }

        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? { BrowseRowView() }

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
            case (let cell as BrowseNameCell, _): cell.show(r, r.isFolder ? nil : model.picture(row))
            case (let cell as BrowseTextCell, .size): cell.show(Self.size(r))
            case (let cell as BrowseTextCell, .kind): cell.show(BrowseIcon.kind(r), help: BrowseIcon.kind(r))
            case (let cell as BrowseTextCell, _):
                // As in Finder: the time only where there's room for it.
                cell.show(Self.date(r, time: column.width >= 150), help: Self.date(r, time: true))
            default: break
            }
        }

        /// "92 KB" and "--", as Finder writes them. `formatted(.byteCount)` would say "92 kB".
        static func size(_ row: BrowseRow) -> String {
            row.size.map { ByteCountFormatter.string(fromByteCount: $0, countStyle: .file) } ?? "--"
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

        /// A row that was only dragged isn't where somebody is.
        func tableView(
            _ tableView: NSTableView, draggingSession session: NSDraggingSession, endedAt point: NSPoint,
            operation: NSDragOperation
        ) {
            table.selectRowIndexes(shown?.focus.map { IndexSet(integer: $0) } ?? IndexSet(), byExtendingSelection: false)
        }

        func tableView(_ tableView: NSTableView, sortDescriptorsDidChange old: [NSSortDescriptor]) {
            guard !telling, let now = tableView.sortDescriptors.first, let key = now.key,
                let by = Column(rawValue: key)
            else { return }
            model.setSort(by.order, reversed: !now.ascending)
        }

        // MARK: Clicks

        @objc private func clicked() {
            let row = table.clickedRow
            // Beside the rows: the keys are for the list all the same.
            if row < 0 { return model.takeKeys() }
            model.click(row)
        }

        @objc private func doubleClicked() {
            guard table.clickedRow >= 0 else { return }
            model.open(table.clickedRow)
        }

        func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
            let r = model.row(row)
            return model.url(row, isFolder: r.isFolder).map { $0 as NSURL }
        }

        func menuNeedsUpdate(_ menu: NSMenu) {
            menu.removeAllItems()
            if menu === columnMenu { return fillColumnMenu() }
            if table.clickedRow >= 0 { BrowseMenu.fill(menu, table.clickedRow, model) }
        }
    }
}

// MARK: - The tree

private final class BrowseFolderCell: NSTableCellView {
    private let arrow = NSButton()
    private let busy = NSProgressIndicator()
    private let icon = NSImageView()
    private let name = label()
    private var indent: NSLayoutConstraint?
    private var toggled: (() -> Void)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        arrow.isBordered = false
        arrow.imagePosition = .imageOnly
        arrow.target = self
        arrow.action = #selector(press)
        arrow.refusesFirstResponder = true
        busy.style = .spinning
        busy.controlSize = .small
        busy.isDisplayedWhenStopped = false
        for v in [arrow, busy, icon] { v.translatesAutoresizingMaskIntoConstraints = false }
        for v in [arrow, busy, icon, name] { addSubview(v) }
        textField = name
        let indent = arrow.leadingAnchor.constraint(equalTo: leadingAnchor)
        self.indent = indent
        NSLayoutConstraint.activate([
            indent,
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
            name.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4),
            name.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    func show(_ row: BrowseTreeRow, toggled: @escaping () -> Void) {
        self.toggled = toggled
        name.stringValue = row.name
        name.textColor = row.isUp ? .secondaryLabelColor : .labelColor
        // Deep down there'd be no room left for the names.
        indent?.constant = 8 + CGFloat(min(row.depth, 8)) * 13
        toolTip = row.isUp ? "Show \(row.name) in the tree" : row.path
        icon.image = row.isUp ? symbol("arrow.up.left", size: 13, .secondaryLabelColor) : BrowseIcon.folder
        let opens = row.hasChildren && !row.loading
        arrow.isHidden = !opens
        arrow.image = symbol(row.expanded ? "chevron.down" : "chevron.right", size: 9, .secondaryLabelColor)
        arrow.setAccessibilityLabel(row.expanded ? "Collapse \(row.name)" : "Expand \(row.name)")
        if row.loading { busy.startAnimation(nil) } else { busy.stopAnimation(nil) }
    }

    @objc private func press() { toggled?() }
}

struct BrowseTree: NSViewRepresentable {
    let model: BrowseModel

    func makeCoordinator() -> Coordinator { Coordinator(model) }
    func makeNSView(context: Context) -> NSScrollView { context.coordinator.make() }
    func updateNSView(_ view: NSScrollView, context: Context) { context.coordinator.show(model.state) }

    @MainActor
    final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate {
        private let model: BrowseModel
        private let table = BrowseNSTable()
        private var version: UInt64?
        private var folder: String?

        init(_ model: BrowseModel) { self.model = model }

        func make() -> NSScrollView {
            table.addTableColumn(NSTableColumn(identifier: .init("folder")))
            table.headerView = nil
            table.style = .plain
            table.rowHeight = 26
            table.intercellSpacing = .zero
            table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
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
            table.setAccessibilityLabel("Folders")
            let scroll = NSScrollView()
            scroll.documentView = table
            scroll.drawsBackground = false
            scroll.hasVerticalScroller = true
            scroll.autohidesScrollers = true
            return scroll
        }

        func show(_ now: BrowseState) {
            guard version != now.tree else { return }
            version = now.tree
            table.reloadData()
            let here = (0..<model.treeCount).first { model.treeRow($0).here }
            table.selectRowIndexes(here.map { IndexSet(integer: $0) } ?? IndexSet(), byExtendingSelection: false)
            // Its row can come later than the folder itself, because those above it are read first.
            if let here, folder != now.folder {
                folder = now.folder
                table.scrollRowToVisible(here)
            }
        }

        func numberOfRows(in tableView: NSTableView) -> Int { model.treeCount }
        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? { BrowseFolderRowView() }

        func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
            let id = NSUserInterfaceItemIdentifier("folder")
            let cell = tableView.makeView(withIdentifier: id, owner: nil) as? BrowseFolderCell ?? BrowseFolderCell()
            cell.identifier = id
            let r = model.treeRow(row)
            cell.show(r) { [model] in model.toggleTree(r) }
            return cell
        }

        /// The folder that's listed is the one that's marked, and the core says when it's another.
        func tableView(
            _ tableView: NSTableView, selectionIndexesForProposedSelection proposed: IndexSet
        ) -> IndexSet { tableView.selectedRowIndexes }

        @objc private func clicked() {
            guard table.clickedRow >= 0 else { return model.takeKeys() }
            model.clickTree(model.treeRow(table.clickedRow))
        }

        @objc private func doubleClicked() {
            guard table.clickedRow >= 0 else { return }
            model.openTree(model.treeRow(table.clickedRow))
        }

        func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
            let r = model.treeRow(row)
            return r.path.isEmpty ? nil : URL(fileURLWithPath: r.path, isDirectory: true) as NSURL
        }
    }
}
