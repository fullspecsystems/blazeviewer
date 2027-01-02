import AppKit
import SwiftUI

/// A field for text with metadata in it (task #369), such as `%artist% - %title%`: as it's typed, or with a capsule in place of each field. Everything
/// about typing, selecting, dragging and Undo is the Mac's own text view.
struct PatternEditor: NSViewRepresentable {
    @Binding var text: String
    let model: RenameModel
    /// Fields are capsules.
    var capsules = false
    var lines = 1
    /// As tall as what's beside it, for a field of one line.
    var height: CGFloat?
    /// Which of the fields it is, for what the signs in it mean.
    var field = RenameModel.Field.pattern
    let label: String

    func makeNSView(context: Context) -> PatternScrollView {
        let scroll = PatternScrollView(lines: lines)
        let editor = scroll.editor
        editor.model = model
        editor.setAccessibilityLabel(label)
        editor.capsules = capsules
        editor.field = field
        editor.show(text)
        editor.changed = { [binding = $text] in binding.wrappedValue = $0 }
        return scroll
    }

    func updateNSView(_ scroll: PatternScrollView, context: Context) {
        let editor = scroll.editor
        editor.changed = { [binding = $text] in binding.wrappedValue = $0 }
        // `$2` is right or wrong by what Find has, and that's another field.
        let of = [model.find, model.regex ? "1" : "0"]
        if editor.paintedWith != of, field != .pattern { editor.repaint(with: of) }
        guard editor.capsules != capsules || editor.pattern != text else { return }
        editor.capsules = capsules
        editor.show(text)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: PatternScrollView, context: Context) -> CGSize? {
        CGSize(width: proposal.width ?? 200, height: height ?? nsView.height)
    }
}

/// With the ring of the Mac's own text fields when somebody types in it. Its frame is the sheet's.
final class PatternScrollView: NSScrollView {
    let editor: PatternTextView
    let height: CGFloat
    private let lines: Int

    init(lines: Int) {
        self.lines = lines
        let font = PatternTextView.font
        let line = ceil(font.ascender - font.descender + font.leading) + 5
        height = line * CGFloat(lines) + 6
        let storage = NSTextStorage()
        let layout = NSLayoutManager()
        storage.addLayoutManager(layout)
        let container = NSTextContainer(size: NSSize(width: 1e6, height: CGFloat.greatestFiniteMagnitude))
        layout.addTextContainer(container)
        // TextKit 1, because a capsule draws itself and has a menu of its own.
        editor = PatternTextView(frame: .zero, textContainer: container)
        super.init(frame: .zero)
        editor.textContainerInset = NSSize(width: 3, height: 4)
        editor.isVerticallyResizable = true
        editor.minSize = .zero
        editor.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        editor.isHorizontallyResizable = lines == 1
        container.widthTracksTextView = lines > 1
        editor.autoresizingMask = [.width]
        documentView = editor
        drawsBackground = false
        borderType = .noBorder
        focusRingType = .exterior
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func tile() {
        super.tile()
        if lines == 1, let line = editor.layoutManager?.defaultLineHeight(for: editor.plainFont) {
            // In the middle, however tall the field is. It sat a little too high (the owner, 2026-12-29).
            let above = max(0, (contentSize.height - line).rounded() / 2)
            if editor.textContainerInset.height != above { editor.textContainerInset.height = above }
        }
        // An empty one can be clicked everywhere.
        editor.minSize = contentSize
    }

    // The ring is around all of it, and not only around the text.
    override var focusRingMaskBounds: NSRect { bounds }
    override func drawFocusRingMask() { NSBezierPath(roundedRect: bounds, xRadius: 5, yRadius: 5).fill() }
}

final class PatternTextView: NSTextView {
    static let font = NSFont.systemFont(ofSize: NSFont.systemFontSize)
    private static let typewriter = NSFont.monospacedSystemFont(ofSize: NSFont.systemFontSize - 0.5, weight: .regular)

    weak var model: RenameModel?
    /// For a field outside the rename window: its signs, and who hears that somebody types in it.
    var signsOf: ((String) -> [RenameSpot])?
    var hasKeys: ((Bool) -> Void)?
    var capsules = false
    var field = RenameModel.Field.pattern
    private(set) var paintedWith: [String] = []
    var plainFont: NSFont { capsules ? Self.font : Self.typewriter }
    var changed: ((String) -> Void)?

    override init(frame: NSRect, textContainer: NSTextContainer?) {
        super.init(frame: frame, textContainer: textContainer)
        isRichText = true
        importsGraphics = false
        allowsUndo = true
        drawsBackground = false
        usesFontPanel = false
        usesRuler = false
        // A pattern is no prose.
        isAutomaticQuoteSubstitutionEnabled = false
        isAutomaticDashSubstitutionEnabled = false
        isAutomaticTextReplacementEnabled = false
        isAutomaticSpellingCorrectionEnabled = false
        isAutomaticLinkDetectionEnabled = false
        isAutomaticDataDetectionEnabled = false
        isContinuousSpellCheckingEnabled = false
        isGrammarCheckingEnabled = false
        if #available(macOS 15, *) { writingToolsBehavior = .none }
        inlinePredictionType = .no
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    private var look: [NSAttributedString.Key: Any] {
        [.font: plainFont, .foregroundColor: NSColor.textColor]
    }

    /// A field takes its steps for Undo with it. They're kept by the sheet's window, which all of its fields share and which
    /// lives on when somebody chooses another way of renaming. The steps of the fields that went away then stayed, for a text
    /// that was gone, and Command-Z once more than there was to undo in the new field reached for it: Blaze ended.
    override func viewWillMove(toWindow newWindow: NSWindow?) {
        if newWindow == nil, let storage = textStorage {
            undoManager?.removeAllActions(withTarget: storage)
        }
        super.viewWillMove(toWindow: newWindow)
    }

    // MARK: Text and pieces

    func pieces(in range: NSRange? = nil) -> [PatternPiece] {
        guard let storage = textStorage else { return [] }
        var all: [PatternPiece] = []
        storage.enumerateAttribute(.attachment, in: range ?? NSRange(location: 0, length: storage.length)) { value, at, _ in
            if let capsule = (value as? NSTextAttachment)?.attachmentCell as? CapsuleCell {
                all += Array(repeating: capsule.piece, count: at.length)
            } else {
                all.append(.text(storage.mutableString.substring(with: at)))
            }
        }
        return all
    }

    /// What it says, as a pattern.
    var pattern: String { capsules ? model?.joined(pieces()) ?? "" : string }

    func show(_ text: String) {
        guard let storage = textStorage else { return }
        undoManager?.removeAllActions(withTarget: storage)
        storage.setAttributedString(attributed(text))
        typingAttributes = look
        paint()
        setSelectedRange(NSRange(location: storage.length, length: 0))
    }

    /// With capsules, if it has those.
    private func attributed(_ text: String) -> NSAttributedString {
        guard capsules, let model else { return NSAttributedString(string: text, attributes: look) }
        let all = NSMutableAttributedString()
        for piece in model.pieces(text) {
            if case .text(let text) = piece {
                all.append(NSAttributedString(string: text, attributes: look))
            } else {
                all.append(capsule(piece))
            }
        }
        return all
    }

    private func capsule(_ piece: PatternPiece) -> NSAttributedString {
        let attachment = NSTextAttachment()
        attachment.attachmentCell = CapsuleCell(piece)
        let text = NSMutableAttributedString(attachment: attachment)
        text.addAttributes(look, range: NSRange(location: 0, length: text.length))
        return text
    }

    /// A field as text has the colour of its capsule.
    private func paint() {
        guard !capsules, let layoutManager else { return }
        let all = NSRange(location: 0, length: (string as NSString).length)
        layoutManager.removeTemporaryAttribute(.foregroundColor, forCharacterRange: all)
        layoutManager.removeTemporaryAttribute(.underlineStyle, forCharacterRange: all)
        for spot in signsOf?(string) ?? model?.signs(string, in: field) ?? [] where NSMaxRange(spot.range) <= all.length {
            layoutManager.addTemporaryAttribute(.foregroundColor, value: RenameSpot.colour(sign: spot.number), forCharacterRange: spot.range)
            // A ( without its ) is underlined, too: red alone says nothing to somebody who doesn't see it.
            if spot.number == 8 {
                layoutManager.addTemporaryAttribute(.underlineStyle, value: NSUnderlineStyle.single.rawValue, forCharacterRange: spot.range)
            }
        }
    }

    func repaint(with of: [String]) {
        paintedWith = of
        paint()
    }

    /// A sign from the list behind the "?".
    func insert(text: String) {
        window?.makeFirstResponder(self)
        replace(selectedRange(), with: NSAttributedString(string: text, attributes: look))
    }

    private func replace(_ range: NSRange, with text: NSAttributedString) {
        guard shouldChangeText(in: range, replacementString: text.string) else { return }
        textStorage?.replaceCharacters(in: range, with: text)
        setSelectedRange(NSRange(location: range.location + text.length, length: 0))
        didChangeText()
    }

    /// From Add Field, at the place where somebody was.
    func insert(field id: String) {
        window?.makeFirstResponder(self)
        // One that's missing is left out, with the text up to the next one. As text it's what people expect to read.
        let piece = PatternPiece.field(id: id, digits: 0, missing: .withText)
        replace(selectedRange(), with: capsules ? capsule(piece) : NSAttributedString(string: "%\(id)%", attributes: look))
    }

    func change(_ cell: CapsuleCell, to piece: PatternPiece?) {
        guard let storage = textStorage else { return }
        storage.enumerateAttribute(.attachment, in: NSRange(location: 0, length: storage.length)) { value, at, stop in
            guard (value as? NSTextAttachment)?.attachmentCell as? CapsuleCell === cell else { return }
            stop.pointee = true
            replace(at, with: piece.map(capsule) ?? NSAttributedString())
        }
    }

    override func didChangeText() {
        super.didChangeText()
        if capsules { makeCapsule() }
        paint()
        model?.isInAField = begun != nil
        changed?(pattern)
        suggest()
    }

    /// Somebody has just typed the second `%` of a field.
    private func makeCapsule() {
        let caret = selectedRange()
        guard caret.length == 0, caret.location > 1, let range = field(endingAt: caret.location) else { return }
        let id = (string as NSString).substring(with: NSRange(location: range.location + 1, length: range.length - 2)).lowercased()
        guard model?.fields("").contains(where: { $0.id == id }) == true else { return }
        replace(range, with: capsule(.field(id: id, digits: 0, missing: .stay)))
    }

    /// `%title%` right before this place.
    private func field(endingAt end: Int) -> NSRange? {
        let text = string as NSString
        guard end > 1, text.character(at: end - 1) == 0x25 else { return nil }
        let before = text.range(of: "%", options: .backwards, range: NSRange(location: 0, length: end - 1))
        guard before.location != NSNotFound, end - before.location > 2 else { return nil }
        // The one before may be the end of another field.
        let signs = text.substring(to: before.location).filter { $0 == "%" }.count
        return signs % 2 == 0 ? NSRange(location: before.location, length: end - before.location) : nil
    }

    // MARK: The list of fields after a %

    /// What has been typed after a `%` that has no other one yet.
    private var begun: NSRange? {
        let caret = selectedRange()
        guard caret.length == 0 else { return nil }
        let text = (string as NSString).substring(to: caret.location)
        guard text.filter({ $0 == "%" }).count % 2 == 1, let at = text.range(of: "%", options: .backwards) else { return nil }
        let word = text[at.upperBound...]
        guard word.count <= 20, !word.contains(where: { "[](),/$".contains($0) || $0 == "\u{fffc}" }) else { return nil }
        return NSRange(at.upperBound..<text.endIndex, in: text)
    }

    private var suggesting = false

    private func suggest() {
        guard !suggesting, begun != nil, undoManager?.isUndoing != true, undoManager?.isRedoing != true, window?.firstResponder === self
        else { return }
        DispatchQueue.main.async { [weak self] in
            guard let self, begun != nil, window?.firstResponder === self else { return }
            suggesting = true
            complete(nil)
            suggesting = false
        }
    }

    override var rangeForUserCompletion: NSRange { begun ?? NSRange(location: NSNotFound, length: 0) }

    override func completions(forPartialWordRange range: NSRange, indexOfSelectedItem index: UnsafeMutablePointer<Int>) -> [String]? {
        guard range.location != NSNotFound, let model else { return nil }
        index.pointee = -1
        let typed = (string as NSString).substring(with: range).lowercased()
        let ids = model.fields(typed).map(\.id)
        // Those that are called so, before those that only have to do with it.
        return ids.filter { $0.hasPrefix(typed) } + ids.filter { !$0.hasPrefix(typed) }
    }

    override func insertCompletion(_ word: String, forPartialWordRange range: NSRange, movement: Int, isFinal: Bool) {
        // While somebody goes through the list, the text stays as they've typed it.
        guard isFinal, movement != NSTextMovement.cancel.rawValue, movement != NSTextMovement.left.rawValue, range.location > 0 else { return }
        let all = NSRange(location: range.location - 1, length: range.length + 1)
        let piece = PatternPiece.field(id: word, digits: 0, missing: .stay)
        replace(all, with: capsules ? capsule(piece) : NSAttributedString(string: "%\(word)%", attributes: look))
    }

    // MARK: Keys and the pasteboard

    override func insertTab(_ sender: Any?) { window?.selectNextKeyView(sender) }
    override func insertBacktab(_ sender: Any?) { window?.selectPreviousKeyView(sender) }
    override func insertNewline(_ sender: Any?) { model?.go() }
    override func cancelOperation(_ sender: Any?) { model?.escape() }

    override func becomeFirstResponder() -> Bool {
        let yes = super.becomeFirstResponder()
        if yes { model?.editor = self }
        if yes { hasKeys?(true) }
        enclosingScrollView?.noteFocusRingMaskChanged()
        return yes
    }

    override func resignFirstResponder() -> Bool {
        let yes = super.resignFirstResponder()
        if yes { hasKeys?(false) }
        return yes
    }

    override var writablePasteboardTypes: [NSPasteboard.PasteboardType] { [.string] }
    override var readablePasteboardTypes: [NSPasteboard.PasteboardType] { [.string] }

    /// Capsules are copied as the pattern they stand for.
    override func writeSelection(to pasteboard: NSPasteboard, type: NSPasteboard.PasteboardType) -> Bool {
        guard type == .string, let model else { return false }
        let text = capsules ? model.joined(pieces(in: selectedRange())) : (string as NSString).substring(with: selectedRange())
        return pasteboard.setString(text, forType: .string)
    }

    override func readSelection(from pasteboard: NSPasteboard, type: NSPasteboard.PasteboardType) -> Bool {
        guard type == .string, let text = pasteboard.string(forType: .string) else { return false }
        put(text)
        return true
    }

    /// From the pasteboard or a drag: one line, and its fields as capsules.
    func put(_ text: String) {
        let line = text.split(whereSeparator: \.isNewline).joined(separator: " ")
        replace(selectedRange(), with: attributed(line))
    }

    /// For whoever can't see the capsules it's the pattern.
    override func accessibilityValue() -> String? { pattern }
}

/// A field in the middle of text, with its own menu.
final class CapsuleCell: NSTextAttachmentCell {
    let piece: PatternPiece

    init(_ piece: PatternPiece) {
        self.piece = piece
        super.init(textCell: "")
    }

    @available(*, unavailable)
    required init(coder: NSCoder) { fatalError() }

    /// Its number of digits is shown as an example: "Track 01".
    var label: String {
        switch piece {
        case .text(let text), .raw(let text): text
        case .field(let id, let digits, _): Self.name(id) + (digits > 1 ? " " + String(repeating: "0", count: digits - 1) + "1" : "")
        }
    }

    private static func name(_ id: String) -> String { id == "iso" ? "ISO" : id.prefix(1).uppercased() + id.dropFirst() }

    private var text: NSAttributedString {
        NSAttributedString(string: label, attributes: [.font: NSFont.systemFont(ofSize: 12, weight: .medium), .foregroundColor: NSColor.labelColor])
    }

    private var optional: Bool {
        if case .field(_, _, let missing) = piece { missing == .leaveOut || missing == .withText } else { false }
    }

    nonisolated override func cellSize() -> NSSize {
        MainActor.assumeIsolated {
            let size = text.size()
            return NSSize(width: ceil(size.width) + 18, height: ceil(size.height) + 3)
        }
    }

    nonisolated override func cellBaselineOffset() -> NSPoint { NSPoint(x: 0, y: -5) }

    nonisolated override func draw(withFrame frame: NSRect, in view: NSView?) {
        MainActor.assumeIsolated {
            let box = frame.insetBy(dx: 1.5, dy: 0.75)
            let path = NSBezierPath(roundedRect: box, xRadius: box.height / 2, yRadius: box.height / 2)
            NSColor.controlAccentColor.withAlphaComponent(optional ? 0.14 : 0.28).setFill()
            path.fill()
            // One that may be left out has a line that's left out here and there, too.
            if optional { path.setLineDash([3, 2], count: 2, phase: 0) }
            NSColor.controlAccentColor.withAlphaComponent(0.85).setStroke()
            path.stroke()
            let size = text.size()
            text.draw(at: NSPoint(x: frame.midX - size.width / 2, y: frame.midY - size.height / 2))
        }
    }

    nonisolated override func highlight(_ flag: Bool, withFrame frame: NSRect, in view: NSView?) {
        draw(withFrame: frame, in: view)
    }

    nonisolated override func wantsToTrackMouse() -> Bool { true }

    nonisolated override func trackMouse(
        with event: NSEvent, in frame: NSRect, of view: NSView?, atCharacterIndex index: Int, untilMouseUp: Bool
    ) -> Bool {
        MainActor.assumeIsolated {
            guard let editor = view as? PatternTextView else { return }
            editor.window?.makeFirstResponder(editor)
            editor.setSelectedRange(NSRange(location: index, length: 1))
            menu(editor).popUp(positioning: nil, at: NSPoint(x: frame.minX, y: frame.maxY + 4), in: editor)
        }
        return true
    }

    /// What somebody can choose about it.
    func menu(_ editor: PatternTextView) -> NSMenu {
        let menu = NSMenu()
        func add(_ title: String, on: Bool = false, _ new: PatternPiece?) {
            let item = BrowseMenu.item(title) { [weak editor] in editor?.change(self, to: new) }
            item.state = on ? .on : .off
            menu.addItem(item)
        }
        guard case .field(let id, let digits, let missing) = piece else {
            menu.addItem(BrowseMenu.item("Edit as Pattern") { [weak editor] in editor?.model?.asText = true })
            menu.addItem(.separator())
            add("Remove", nil)
            return menu
        }
        // Every file has these.
        if !["name", "folder", "counter", "ending", "date modified"].contains(id) {
            menu.addItem(.sectionHeader(title: "If a File Has No \(Self.name(id))"))
            let ways: [(String, PatternPiece.Missing)] = [
                ("Leave It Out", .leaveOut), ("Leave It Out, with the Text After It", .withText), ("Don’t Rename That File", .stay),
                ("Use the Current Name", .name),
            ]
            for (title, to) in ways {
                add(title, on: missing == to, .field(id: id, digits: digits, missing: to))
            }
            menu.addItem(.separator())
        }
        if ["track", "tracks", "disc", "discs", "counter"].contains(id) {
            menu.addItem(.sectionHeader(title: "Digits"))
            for (title, to) in [("1", 0), ("01", 2), ("001", 3), ("0001", 4)] {
                add(title, on: digits == to, .field(id: id, digits: to, missing: missing))
            }
            menu.addItem(.separator())
        }
        add("Remove", nil)
        return menu
    }
}
