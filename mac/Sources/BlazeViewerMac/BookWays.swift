import AppKit
import SwiftUI

/// The end of a book's page (task #461): an arrow to each side, the chapter's name between them, a line with how far into the book it is, and the number.
/// Real buttons, so the keyboard, VoiceOver and a resting pointer have them as anywhere else.
@MainActor final class BookWays: NSView {
    struct What: Equatable, Decodable {
        var title: String
        var part, parts: Int
        var back, next: Bool
    }

    /// With more parts than this, pieces of the line would be too fine, and it's one line with a dot.
    nonisolated static let pieces = 30
    nonisolated static let height: CGFloat = 76

    private(set) var what: What?
    private(set) var back = BookArrow(symbol: "chevron.left", says: "Previous Part")
    private(set) var next = BookArrow(symbol: "chevron.right", says: "Next Part")
    private let title = NSTextField(labelWithString: "")
    private let count = NSTextField(labelWithString: "")
    private var ink = NSColor.labelColor
    /// `true`: on.
    var turn: (Bool) -> Void = { _ in }
    /// Each piece of the line leads to its part (the owner, 2027-01-02). Counted from 0, as what it's called is.
    var go: (Int) -> Void = { _ in }
    var says: (Int) -> String = { "Part \($0 + 1)" }
    /// The part whose piece the pointer is on. Its name stands in the place of this one's meanwhile.
    private(set) var near: Int?
    private var tracking: NSTrackingArea?
    /// Much higher than the line looks, and the gaps belong to it, so that no click falls between two pieces.
    static let reach: CGFloat = 24

    init() {
        super.init(frame: .zero)
        for label in [title, count] {
            label.alignment = .center
            label.lineBreakMode = .byTruncatingTail
            addSubview(label)
        }
        for arrow in [back, next] {
            arrow.target = self
            arrow.action = #selector(pressed)
            addSubview(arrow)
        }
        setAccessibilityElement(true)
        setAccessibilityRole(.slider)
    }

    @available(*, unavailable) required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }

    /// A hand where a click leads somewhere, and the plain arrow over the rest, as nothing here can be selected.
    func cursor(at place: NSPoint) -> NSCursor {
        let leads = part(at: place) != nil || [back, next].contains { $0.isEnabled && $0.frame.contains(place) }
        return leads ? .pointingHand : .arrow
    }

    /// The part that a click there leads to.
    func part(at place: NSPoint) -> Int? {
        guard let what, what.parts > 1, line.width > 0, line.insetBy(dx: -4, dy: (4 - Self.reach) / 2).contains(place) else { return nil }
        let across = (place.x - line.minX) / line.width
        let at = what.parts <= Self.pieces ? (across * CGFloat(what.parts)).rounded(.down) : (across * CGFloat(what.parts - 1)).rounded()
        return min(max(Int(at), 0), what.parts - 1)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        tracking = NSTrackingArea(rect: bounds, options: [.mouseMoved, .mouseEnteredAndExited, .activeInActiveApp], owner: self)
        tracking.map(addTrackingArea)
    }

    override func mouseMoved(with event: NSEvent) { points(at: convert(event.locationInWindow, from: nil)) }
    override func mouseExited(with event: NSEvent) { points(at: nil) }

    func points(at place: NSPoint?) {
        let now = place.flatMap(part(at:))
        guard now != near else { return }
        near = now
        names()
        needsDisplay = true
    }

    /// Of the page that's there, or of the one that a click leads to.
    private func names() {
        guard let what else { return }
        title.stringValue = near.map(says) ?? what.title
        title.textColor = near == nil ? ink : ink.withAlphaComponent(0.75)
    }

    override func mouseDown(with event: NSEvent) {
        // What's behind it is a text that would begin to select.
        points(at: convert(event.locationInWindow, from: nil))
    }

    override func mouseUp(with event: NSEvent) {
        guard let near, part(at: convert(event.locationInWindow, from: nil)) == near else { return }
        go(near)
    }

    // For VoiceOver the line is one thing that can be moved, and not a button for each part.
    override func accessibilityValue() -> Any? { what.map { "Part \($0.part.formatted()) of \($0.parts.formatted())" } }
    override func accessibilityPerformIncrement() -> Bool {
        guard what?.next == true else { return false }
        turn(true)
        return true
    }
    override func accessibilityPerformDecrement() -> Bool {
        guard what?.back == true else { return false }
        turn(false)
        return true
    }

    override func resetCursorRects() { addCursorRect(bounds, cursor: .arrow) }

    @objc private func pressed(_ arrow: BookArrow) { turn(arrow === next) }

    func show(_ what: What, ink: NSColor) {
        guard what != self.what || ink != self.ink else { return }
        (self.what, self.ink, near) = (what, ink, nil)
        title.font = .systemFont(ofSize: 14, weight: .semibold)
        names()
        title.toolTip = what.title.isEmpty ? nil : what.title
        // Digits of their own width: with equal ones, a 1 has air on its left, and "4 of 15" looked off (the owner, 2027-01-02).
        let of = NSMutableAttributedString(
            string: what.part.formatted(), attributes: [.font: NSFont.systemFont(ofSize: 12.5, weight: .bold), .foregroundColor: ink])
        of.append(
            NSAttributedString(
                string: " of \(what.parts.formatted())",
                attributes: [.font: NSFont.systemFont(ofSize: 12.5, weight: .regular), .foregroundColor: ink.withAlphaComponent(0.6)]))
        let middle = NSMutableParagraphStyle()
        middle.alignment = .center
        of.addAttribute(.paragraphStyle, value: middle, range: NSRange(location: 0, length: of.length))
        count.attributedStringValue = of
        // One that leads nowhere stays where it is, so that nothing moves.
        for (arrow, on) in [(back, what.back), (next, what.next)] {
            arrow.isEnabled = on
            arrow.ink = ink
        }
        setAccessibilityLabel(what.title.isEmpty ? "Place in the Book" : what.title)
        needsLayout = true
        needsDisplay = true
    }

    /// The line, between the two arrows and at their middle.
    private var line: CGRect {
        let left = BookArrow.size + 18
        return CGRect(x: left, y: bounds.midY - 2, width: max(bounds.width - 2 * left, 0), height: 4)
    }

    override func layout() {
        super.layout()
        let size = BookArrow.size
        back.frame = CGRect(x: 0, y: (bounds.midY - size / 2).rounded(), width: size, height: size)
        next.frame = CGRect(x: bounds.width - size, y: back.frame.minY, width: size, height: size)
        title.frame = CGRect(x: line.minX, y: line.minY - 27, width: line.width, height: 20)
        count.frame = CGRect(x: line.minX, y: line.maxY + 9, width: line.width, height: 18)
    }

    override func draw(_ dirty: NSRect) {
        guard let what, what.parts > 1, line.width > 0 else { return }
        for (part, place) in Self.places(what, line) {
            (part == 0 ? ink : ink.withAlphaComponent(part < 0 ? 0.45 : 0.16)).setFill()
            NSBezierPath(roundedRect: place, xRadius: place.height / 2, yRadius: place.height / 2).fill()
        }
        // The piece under the pointer is thicker. On one line with a dot, a second and smaller one shows where a click goes.
        guard let near, near != what.part - 1 else { return }
        ink.withAlphaComponent(0.7).setFill()
        let places = Self.places(what, line)
        let here = what.parts <= Self.pieces
            ? places[near].1.insetBy(dx: 0, dy: -2)
            : CGRect(x: line.minX + (line.width - 8) * CGFloat(near) / CGFloat(what.parts - 1), y: line.midY - 4, width: 8, height: 8)
        NSBezierPath(roundedRect: here, xRadius: here.height / 2, yRadius: here.height / 2).fill()
    }

    /// What's drawn of the line: -1 for what somebody has been through, 0 for where they are, and 1 for what comes.
    static func places(_ what: What, _ line: CGRect) -> [(Int, CGRect)] {
        let at = min(max(what.part, 1), what.parts) - 1
        if what.parts <= pieces {
            let gap: CGFloat = 4, each = (line.width - gap * CGFloat(what.parts - 1)) / CGFloat(what.parts)
            return (0..<what.parts).map { n in
                ((n - at).signum(), CGRect(x: line.minX + CGFloat(n) * (each + gap), y: line.minY, width: each, height: line.height))
            }
        }
        let dot: CGFloat = 10
        let x = line.minX + (line.width - dot) * CGFloat(at) / CGFloat(what.parts - 1)
        return [
            (-1, CGRect(x: line.minX, y: line.minY, width: max(x - line.minX - 3, 0), height: line.height)),
            (1, CGRect(x: x + dot + 3, y: line.minY, width: max(line.maxX - x - dot - 3, 0), height: line.height)),
            (0, CGRect(x: x, y: line.midY - dot / 2, width: dot, height: dot)),
        ].filter { $0.1.width > 0 }
    }
}

/// A round button with a thin edge.
@MainActor final class BookArrow: NSButton {
    static let size: CGFloat = 44
    var ink = NSColor.labelColor { didSet { needsDisplay = true } }
    private var near = false { didSet { needsDisplay = true } }

    init(symbol: String, says: String) {
        super.init(frame: .zero)
        isBordered = false
        imagePosition = .imageOnly
        image = NSImage(systemSymbolName: symbol, accessibilityDescription: says)?.withSymbolConfiguration(.init(pointSize: 15, weight: .semibold))
        toolTip = says
        setAccessibilityLabel(says)
        // Page Up and Page Down do the same, and the keys stay with the page after a click.
        refusesFirstResponder = true
    }

    @available(*, unavailable) required init?(coder: NSCoder) { nil }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .cursorUpdate, .activeInActiveApp], owner: self))
    }

    override func mouseEntered(with event: NSEvent) { near = true }
    override func mouseExited(with event: NSEvent) { near = false }
    override func resetCursorRects() { addCursorRect(bounds, cursor: isEnabled ? .pointingHand : .arrow) }
    override func cursorUpdate(with event: NSEvent) { (isEnabled ? NSCursor.pointingHand : .arrow).set() }

    override func draw(_ dirty: NSRect) {
        let strong: CGFloat = isEnabled ? 1 : 0.3
        let ring = NSBezierPath(ovalIn: bounds.insetBy(dx: 0.75, dy: 0.75))
        if isEnabled, near || isHighlighted {
            ink.withAlphaComponent(isHighlighted ? 0.2 : 0.1).setFill()
            ring.fill()
        }
        ring.lineWidth = 1
        ink.withAlphaComponent(0.32 * strong).setStroke()
        ring.stroke()
        guard let image else { return }
        let tinted = image.withSymbolConfiguration(image.symbolConfiguration.applying(.init(paletteColors: [ink.withAlphaComponent(0.9 * strong)]))) ?? image
        let size = tinted.size
        // A chevron looks right a little toward where it points.
        let to: CGFloat = image.accessibilityDescription == "Next Part" ? 1 : -1
        tinted.draw(in: CGRect(x: bounds.midX - size.width / 2 + to, y: bounds.midY - size.height / 2, width: size.width, height: size.height), from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
    }
}

/// The same below a page that's only a picture, and so is a photo. It lies on the window's own background.
struct BookBar: NSViewRepresentable {
    let ways: BookWays.What
    let page: CGColor
    let model: CoreModel

    func makeNSView(context: Context) -> BookWays { BookWays() }

    func updateNSView(_ view: BookWays, context: Context) {
        view.turn = { [weak model] in model?.turnBook($0) }
        view.go = { [weak model] in model?.goInBook(to: $0) }
        view.says = { [weak model] in model?.nameInBook(of: $0) ?? "" }
        view.show(ways, ink: Self.ink(on: page))
    }

    /// White or black, whichever can be read there.
    static func ink(on page: CGColor) -> NSColor {
        let page = NSColor(cgColor: page)?.usingColorSpace(.sRGB) ?? .black
        let light = 0.299 * page.redComponent + 0.587 * page.greenComponent + 0.114 * page.blueComponent
        return light < 0.55 ? NSColor(white: 1, alpha: 0.92) : NSColor(white: 0, alpha: 0.86)
    }
}
