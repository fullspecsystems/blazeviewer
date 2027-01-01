import AppKit

/// The scroll bar of a text. The text isn't in a scroll view, because nobody knows how high a file of gigabytes is, and a scroller by itself never shows its
/// knob where bars lie over what they scroll: that's the scroll view's doing. So there the knob is made here, as the system's looks and behaves:
/// it comes with each scroll and when the pointer is at the edge, gets wider under it, and goes when nothing moves (the owner, 2027-01-01).
final class TextBar: NSScroller {
    private(set) var lies = NSScroller.preferredScrollerStyle == .overlay
    private var rest: Timer?
    private let track = CALayer(), knob = CALayer()
    private var pointed = false { didSet { if pointed != oldValue { place() } } }
    private var held = false { didSet { if held != oldValue { place() } } }
    /// For tests: how long it stays.
    var stays: TimeInterval = 1.2

    /// Another knob than this can't be grabbed.
    private static let least: CGFloat = 36

    override class var isCompatibleWithOverlayScrollers: Bool { true }

    override init(frame: NSRect) {
        super.init(frame: frame)
        // A style of its own, so that it answers the mouse in both ways. How it looks is decided below.
        scrollerStyle = .legacy
        wantsLayer = true
        layer?.addSublayer(track)
        layer?.addSublayer(knob)
        alphaValue = lies ? 0 : 1
        NotificationCenter.default.addObserver(
            self, selector: #selector(styleChanged), name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
    }

    @available(*, unavailable) required init?(coder: NSCoder) { nil }

    /// Somebody has plugged in a mouse, or has changed it in System Settings.
    @objc private func styleChanged() { lie(NSScroller.preferredScrollerStyle == .overlay) }

    func lie(_ over: Bool) {
        guard over != lies else { return }
        (lies, scrollerStyle) = (over, .legacy)
        rest?.invalidate()
        alphaValue = over ? 0 : 1
        needsDisplay = true
        place()
        superview?.needsLayout = true
    }

    /// So much of the text is on the screen, and so far down. Both go from 0 to 1.
    func set(part: CGFloat, at: Double) {
        let part = max(part, min(Self.least / max(bounds.height, 1), 1))
        guard part != knobProportion || at != doubleValue else { return }
        (knobProportion, doubleValue) = (part, at)
        place()
    }

    /// Something has moved.
    func show() {
        rest?.invalidate()
        guard lies else { return }
        // At once, also while it's on its way out.
        NSAnimationContext.runAnimationGroup {
            $0.duration = 0
            animator().alphaValue = 1
        }
        rest = .scheduledTimer(withTimeInterval: stays, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated { self?.leave() }
        }
    }

    private func leave() {
        guard lies, !pointed, !held else { return }
        animator().alphaValue = 0
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil { rest?.invalidate() }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.filter { $0.owner === self }.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self))
    }

    override func mouseEntered(with event: NSEvent) {
        pointed = true
        show()
    }

    override func mouseExited(with event: NSEvent) {
        pointed = false
        show()
    }

    /// It comes back when the button is let go.
    override func mouseDown(with event: NSEvent) {
        held = true
        show()
        super.mouseDown(with: event)
        held = false
        show()
    }

    override func layout() {
        super.layout()
        place()
    }

    override var knobStyle: NSScroller.KnobStyle { didSet { if knobStyle != oldValue { place() } } }

    /// The knob and its track are layers of their own, so a scroll only moves one. As the scroller's own drawing it was painted twice, AppKit's doing.
    private func place() {
        let wide = pointed || held
        let width: CGFloat = wide ? 11 : 7
        let room = rect(for: .knob)
        let ink: NSColor = knobStyle == .light ? .white : .black
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        track.isHidden = !lies || !wide
        track.frame = bounds
        track.backgroundColor = ink.withAlphaComponent(0.1).cgColor
        knob.isHidden = !lies || room.isEmpty
        knob.frame = CGRect(x: bounds.maxX - width - 2, y: room.minY + 2, width: width, height: max(room.height - 4, width))
        knob.cornerRadius = width / 2
        knob.backgroundColor = ink.withAlphaComponent(0.5).cgColor
        CATransaction.commit()
    }

    override func drawKnobSlot(in slot: NSRect, highlight: Bool) {
        if !lies { super.drawKnobSlot(in: slot, highlight: highlight) }
    }

    override func drawKnob() {
        if !lies { super.drawKnob() }
    }
}
