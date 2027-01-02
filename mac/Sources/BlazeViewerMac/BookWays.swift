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
        setAccessibilityRole(.group)
    }

    @available(*, unavailable) required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }

    /// A hand where a click leads somewhere, and the plain arrow over the rest, as nothing here can be selected.
    func cursor(at place: NSPoint) -> NSCursor {
        [back, next].contains { $0.isEnabled && $0.frame.contains(place) } ? .pointingHand : .arrow
    }

    override func resetCursorRects() { addCursorRect(bounds, cursor: .arrow) }

    @objc private func pressed(_ arrow: BookArrow) { turn(arrow === next) }

    func show(_ what: What, ink: NSColor) {
        guard what != self.what || ink != self.ink else { return }
        (self.what, self.ink) = (what, ink)
        title.stringValue = what.title
        title.font = .systemFont(ofSize: 14, weight: .semibold)
        title.textColor = ink
        title.toolTip = what.title.isEmpty ? nil : what.title
        let of = NSMutableAttributedString(
            string: what.part.formatted(), attributes: [.font: NSFont.monospacedDigitSystemFont(ofSize: 12.5, weight: .bold), .foregroundColor: ink])
        of.append(
            NSAttributedString(
                string: " of \(what.parts.formatted())",
                attributes: [.font: NSFont.monospacedDigitSystemFont(ofSize: 12.5, weight: .regular), .foregroundColor: ink.withAlphaComponent(0.6)]))
        let middle = NSMutableParagraphStyle()
        middle.alignment = .center
        of.addAttribute(.paragraphStyle, value: middle, range: NSRange(location: 0, length: of.length))
        count.attributedStringValue = of
        // One that leads nowhere stays where it is, so that nothing moves.
        for (arrow, on) in [(back, what.back), (next, what.next)] {
            arrow.isEnabled = on
            arrow.ink = ink
        }
        setAccessibilityLabel([what.title, "Part \(what.part.formatted()) of \(what.parts.formatted())"].filter { !$0.isEmpty }.joined(separator: ", "))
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
    let turn: (Bool) -> Void

    func makeNSView(context: Context) -> BookWays { BookWays() }

    func updateNSView(_ view: BookWays, context: Context) {
        view.turn = turn
        view.show(ways, ink: Self.ink(on: page))
    }

    /// White or black, whichever can be read there.
    static func ink(on page: CGColor) -> NSColor {
        let page = NSColor(cgColor: page)?.usingColorSpace(.sRGB) ?? .black
        let light = 0.299 * page.redComponent + 0.587 * page.greenComponent + 0.114 * page.blueComponent
        return light < 0.55 ? NSColor(white: 1, alpha: 0.92) : NSColor(white: 0, alpha: 0.86)
    }
}
