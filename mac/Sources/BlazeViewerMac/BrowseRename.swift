import AppKit

/// The field for a new name, over the name in a row of the list or under a tile of the grid (task #360).
///
/// Finder's way: the part before the ending is selected, and for a folder all of it. Return takes the name, Escape
/// leaves the old one, a click anywhere else takes it, and a name that hasn't changed does nothing. Why a name can't
/// be, the core says: while it's typed and when it's taken, and that's shown under the field.
///
/// The field lies over the table and is no part of a row. So what's typed stays when the rows are made anew under it,
/// as they are when Blaze comes to the front and the folder is read again. It knows its file by the path and goes
/// where that file's row is then.
@MainActor
final class BrowseRename: NSObject, NSTextFieldDelegate {
    /// Where the field goes for a row, in the table's coordinates.
    struct Place: Equatable {
        var frame: NSRect
        var centred = false
    }

    /// The part of a name that's selected when the field opens: without the ending, as in Finder. All of a folder's,
    /// and all of a name that's nothing but an ending, like `.gitignore`.
    static func stem(of name: String, isFolder: Bool) -> NSRange {
        let whole = name as NSString
        let stem = whole.deletingPathExtension as NSString
        return NSRange(location: 0, length: isFolder || stem.length == 0 ? whole.length : stem.length)
    }

    private let model: BrowseModel
    private unowned let table: NSTableView
    private let place: (Int) -> Place?
    let field = BrowseRenameField()
    let note = BrowseRenameNote()
    /// What's being renamed: its path, by which it's found again, its name before, and the row it was last seen in.
    private var what: (path: String, name: String, isFolder: Bool, row: Int)?
    private var clicks: Any?
    private var closing: Any?
    /// The field is on its way out, and its losing the keyboard means nothing.
    private var ending = false

    var isOpen: Bool { what != nil }
    /// The row the field is over.
    var row: Int? { what?.row }

    /// `place`: where the field goes for a row of the model, or nil if that row can't be drawn.
    init(_ model: BrowseModel, in table: NSTableView, place: @escaping (Int) -> Place?) {
        (self.model, self.table, self.place) = (model, table, place)
        super.init()
        field.delegate = self
    }

    /// The one way in. The row is the selection then, as it is in Finder, and the photo stays.
    func begin(_ at: BrowseAt) {
        if isOpen { take(staying: false) }
        guard let r = model.row(at), let path = model.path(at) else { return }
        what = (path, r.name, r.isFolder, at.row)
        model.nameBegins(at)
        if !(r.selected && model.state.selected == 1) { model.pickRows(at.version, [at.row], keep: false) }
        // That may have drawn the rows again, and found the file gone.
        guard let now = what else { return }
        field.stringValue = now.name
        note.say(nil)
        table.addSubview(field)
        table.addSubview(note)
        lay()
        field.scrollToVisible(field.bounds.insetBy(dx: 0, dy: -8))
        field.window?.makeFirstResponder(field)
        field.currentEditor()?.selectedRange = Self.stem(of: now.name, isFolder: now.isFolder)
        watchClicks()
        watchTheWindow()
    }

    /// The rows may be others now. The field goes where its file is, and goes away without a word if the file is gone.
    func follow() {
        guard let now = what else { return }
        if let row = model.row(ofPath: now.path, near: now.row) {
            what?.row = row
            lay()
        } else if !(model.state.reading || model.state.pending) {
            // While the folder is being read there may be no rows at all for a moment.
            end()
        }
    }

    /// Return: the name as it's typed. If it can't be, the field stays and says why.
    func take() { take(staying: true) }

    /// Escape: the old name.
    func leave() { end() }

    /// The list or the grid is going away: as a click elsewhere.
    func close() { take(staying: false) }

    /// `staying`: the field keeps the keyboard if the name can't be, so that somebody can put it right. After a click
    /// elsewhere there's nobody there to do that, so a message says why and the old name stays.
    private func take(staying: Bool) {
        guard let now = what, !ending else { return }
        let name = field.stringValue
        guard name != now.name, staying || !name.isEmpty else { return end() }
        guard let row = model.row(ofPath: now.path, near: now.row) else { return end() }
        let trouble = model.rename(BrowseAt(row: row, version: model.state.version), to: name)
        if let trouble, staying {
            note.say(trouble)
            lay()
        } else {
            if let trouble { model.say(trouble) }
            end()
        }
    }

    private func end() {
        guard isOpen, !ending else { return }
        ending = true
        if let clicks { NSEvent.removeMonitor(clicks) }
        if let closing { NotificationCenter.default.removeObserver(closing) }
        (clicks, closing) = (nil, nil)
        what = nil
        // The keyboard goes back to where it was before somebody typed, as it does from the filter.
        if let window = field.window, field.currentEditor() != nil { window.makeFirstResponder(nil) }
        field.removeFromSuperview()
        note.removeFromSuperview()
        ending = false
    }

    private func lay() {
        guard let now = what, let place = place(now.row) else { return }
        field.alignment = place.centred ? .center : .natural
        field.frame = table.backingAlignedRect(place.frame, options: .alignAllEdgesNearest)
        let size = note.fittingSize
        let x = place.centred ? place.frame.midX - size.width / 2 : place.frame.minX
        // Under the field, and inside the table.
        let most = max(table.bounds.maxX - size.width - 4, 4)
        note.frame = NSRect(x: min(max(x, 4), most), y: place.frame.maxY + 3, width: size.width, height: size.height)
    }

    /// The table never takes the keyboard, so a click on another row wouldn't take it from the field. Any click that
    /// isn't in the field takes the name, and then does what it does.
    private func watchClicks() {
        guard clicks == nil else { return }
        clicks = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) {
            [weak self] event in
            MainActor.assumeIsolated { self?.clicked(event) }
            return event
        }
    }

    /// Closing Blaze takes the keyboard from the field as well, but nobody has confirmed the name then: the old one stays (Ember found it on Windows, 2026-12-30).
    private func watchTheWindow() {
        guard closing == nil, let window = field.window else { return }
        closing = NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: window, queue: nil) {
            [weak self] _ in MainActor.assumeIsolated { self?.end() }
        }
    }

    func clicked(_ event: NSEvent) {
        // One without a window is on the menu bar, where Paste is about this field and Quit gives no name.
        guard isOpen, let window = event.window else { return }
        // A question of ours lies over the window, such as the one before quitting. Its answer is no answer about this name (Fabio, 2026-12-30).
        if window.sheetParent != nil || NSApp.modalWindow != nil { return }
        // On the red button Blaze closes, and nobody has confirmed the name. Whoever lets go beside it goes on typing.
        if let close = window.standardWindowButton(.closeButton), close.window === window,
            close.bounds.contains(close.convert(event.locationInWindow, from: nil))
        {
            return
        }
        if event.window === field.window, field.frame.contains(table.convert(event.locationInWindow, from: nil)) { return }
        // It says nothing about the name, which may be half typed.
        if Press.onlyMoves(event, model) { return }
        take(staying: false)
    }

    // MARK: The field's keys

    func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
        switch command {
        case #selector(NSResponder.insertNewline(_:)), #selector(NSResponder.insertTab(_:)),
            #selector(NSResponder.insertBacktab(_:)):
            take()
        case #selector(NSResponder.cancelOperation(_:)):
            leave()
        default:
            // The arrows, Home, End and deleting are the text's.
            return false
        }
        return true
    }

    func controlTextDidChange(_ notification: Notification) {
        let name = field.stringValue
        note.say(name == what?.name ? nil : model.trouble(with: name))
        lay()
    }

    /// The keyboard went somewhere else without a click: to the filter with ⌘F, for one.
    func controlTextDidEndEditing(_ notification: Notification) {
        if !ending { take(staying: false) }
    }
}

/// The field itself. The key monitor knows it by its class: while it has the keyboard, no key means anything to Browse.
final class BrowseRenameField: NSTextField {
    init() {
        super.init(frame: .zero)
        isBezeled = true
        bezelStyle = .squareBezel
        isEditable = true
        drawsBackground = true
        backgroundColor = .textBackgroundColor
        font = .systemFont(ofSize: NSFont.systemFontSize)
        usesSingleLineMode = true
        cell?.wraps = false
        cell?.isScrollable = true
        wantsLayer = true
        layer?.cornerRadius = 6
        layer?.zPosition = 3
        setAccessibilityLabel("Name")
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    /// The system's field lets what's under it through (seen on macOS 27), and under it is the name that's being
    /// changed: its letters showed behind the ones being typed. So the field has a ground of its own.
    private func paint() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.backgroundColor = NSColor.textBackgroundColor.cgColor
        }
    }

    override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        paint()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        paint()
    }
}

/// Why the name can't be, under the field.
final class BrowseRenameNote: NSView {
    private let text = NSTextField(labelWithString: "")

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 5
        layer?.borderWidth = 0.5
        layer?.zPosition = 3
        text.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        text.translatesAutoresizingMaskIntoConstraints = false
        addSubview(text)
        NSLayoutConstraint.activate([
            text.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 7),
            text.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -7),
            text.topAnchor.constraint(equalTo: topAnchor, constant: 3),
            text.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -3),
        ])
        isHidden = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not from a nib") }

    var words: String { isHidden ? "" : text.stringValue }

    func say(_ trouble: String?) {
        text.stringValue = trouble ?? ""
        isHidden = trouble == nil
        setAccessibilityLabel(trouble)
        paint()
    }

    /// A click on it is a click elsewhere.
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    private func paint() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            layer?.backgroundColor = NSColor.windowBackgroundColor.cgColor
            layer?.borderColor = NSColor.separatorColor.cgColor
        }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        paint()
    }
}
