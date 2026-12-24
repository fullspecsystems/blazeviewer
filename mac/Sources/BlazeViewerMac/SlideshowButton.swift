import AppKit

/// The slideshow's button in the toolbar. While it runs, the accent color fills it from the left as the
/// slide goes by (task #292).
///
/// macOS draws all of it: over the button lie two more of the same kind that are switched on, a dimmed
/// one, and one with a mask that grows. So the shape, the color, the glass and the gray of a window in
/// the background are the system's, in any version. The mask moves by itself, one animation for each slide,
/// so nobody has to draw while a photo stands.
final class SlideshowButton: NSButton {
    /// How far the slide was, and when.
    struct Fill: Equatable {
        /// 0 to 1.
        var part: Double
        /// Seconds until it's full. 0: it stands still.
        var left: Double
        var at = CACurrentMediaTime()

        /// The same, seen from now.
        func now(_ now: TimeInterval = CACurrentMediaTime()) -> Fill {
            guard left > 0 else { return self }
            let gone = min(max(now - at, 0), left)
            return Fill(part: part + (1 - part) * gone / left, left: left - gone, at: now)
        }
    }

    /// It takes no clicks and says nothing: that's for the real one, underneath.
    private final class Copy: NSButton {
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override var acceptsFirstResponder: Bool { false }
    }

    /// Close enough to the full color that the button never looks switched off.
    private static let dimmed = 0.7

    private(set) var isRunning = false
    private var fill: Fill?
    private var copies: [Copy] = []
    private let mask = CALayer()
    private var placed: (Fill, CGSize)?

    func sync(running: Bool, title: String, fill: Fill?) {
        isRunning = running
        self.fill = running ? fill : nil
        if self.title != title { self.title = title }
        // Under the copies it's off, or the dimmed one would be on top of the full color.
        state = running && fill == nil ? .on : .off
        if self.fill == nil {
            copies.forEach { $0.removeFromSuperview() }
            (copies, placed) = ([], nil)
        } else {
            if copies.isEmpty { addCopies() }
            for copy in copies where copy.title != title { copy.title = title }
            place()
        }
    }

    private func addCopies() {
        // What the toolbar has given this one. With another, the icon and the time would show twice.
        var size = controlSize
        if #available(macOS 26, *), size == .regular { size = .extraLarge }
        copies = [Self.dimmed, 1].map { alpha in
            let copy = Copy(title: title, image: image ?? NSImage(), target: nil, action: nil)
            copy.setButtonType(.pushOnPushOff)
            copy.bezelStyle = bezelStyle
            copy.imagePosition = imagePosition
            copy.focusRingType = .none
            copy.controlSize = size
            copy.state = .on
            copy.alphaValue = alpha
            copy.setAccessibilityElement(false)
            copy.translatesAutoresizingMaskIntoConstraints = false
            addSubview(copy)
            NSLayoutConstraint.activate([
                copy.leadingAnchor.constraint(equalTo: leadingAnchor),
                copy.trailingAnchor.constraint(equalTo: trailingAnchor),
                copy.topAnchor.constraint(equalTo: topAnchor),
                copy.bottomAnchor.constraint(equalTo: bottomAnchor),
            ])
            return copy
        }
        blazeTrace("slideshow button: size \(controlSize.rawValue), \(bounds.size), copies \(size.rawValue)")
        mask.backgroundColor = .black
        mask.anchorPoint = .zero
        copies[1].wantsLayer = true
        copies[1].layer?.mask = mask
    }

    override func layout() {
        super.layout()
        place()
    }

    private func place() {
        guard let fill, !copies.isEmpty, bounds.width > 0 else { return }
        if let placed, placed.0 == fill, placed.1 == bounds.size { return }
        placed = (fill, bounds.size)
        let here = fill.now()
        let grows = here.left > 0
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        mask.removeAllAnimations()
        mask.position = .zero
        mask.bounds = CGRect(
            x: 0, y: 0, width: bounds.width * (grows ? 1 : here.part), height: bounds.height)
        if grows {
            let grow = CABasicAnimation(keyPath: "bounds.size.width")
            grow.fromValue = bounds.width * here.part
            grow.toValue = bounds.width
            grow.duration = here.left
            mask.add(grow, forKey: "grow")
        }
        CATransaction.commit()
    }

    override func highlight(_ flag: Bool) {
        super.highlight(flag)
        copies.forEach { $0.highlight(flag) }
    }

    override func accessibilityValue() -> Any? { isRunning ? 1 : 0 }
}
