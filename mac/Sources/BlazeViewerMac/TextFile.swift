// A text file (task #173). The core says which lines are on the screen, where they wrap and what's selected, and this draws them. Each
// line is a layer of its own: scrolling moves those that are there, and only what comes into sight is drawn.

import AppKit
import BlazeMacFfi
import SwiftUI

struct TextFile: NSViewRepresentable {
    let model: CoreModel

    func makeNSView(context: Context) -> TextFileView {
        let view = TextFileView(source: model.text)
        model.textFile = view
        view.changed = { [weak model] in
            guard let model else { return }
            if model.textPageNumber != 0 { model.markdown.follow() }
            model.textFinder.follow()
        }
        return view
    }

    func updateNSView(_ view: TextFileView, context: Context) {
        view.top = model.textTop
    }
}

/// Where the text comes from, and where the mouse goes. It's the core's.
@MainActor protocol TextFileSource: AnyObject {
    var textSeq: UInt64 { get }
    /// Which text it is, and which side of it.
    var textNumber: UInt64 { get }
    func textPage() -> TextPageFfi
    func textLine(_ line: Int) -> TextLine
    /// For VoiceOver.
    func textAloud() -> TextAloud
    var textFont: String { get }
    var textTrouble: [String] { get }
    func textResize(lines: CGFloat, columns: Int)
    /// How many of the lines were too many, because the text has come to an end.
    @discardableResult func textScroll(lines: CGFloat) -> CGFloat
    func textScroll(to part: Double)
    func textPress(line: Int, at: Int, clicks: Int, extend: Bool)
    func textDrag(line: Int, at: Int)
    func textMenu(at event: NSEvent, in view: NSView)
}

/// One line, as it's drawn. The same one again needs no drawing.
struct TextLine: Equatable {
    /// The row in the file, and where in it the line begins.
    struct Name: Hashable {
        var row: UInt64
        var from: UInt32
    }

    /// Something that stands for a sign nobody can see, or for broken bytes.
    struct Mark: Equatable {
        var range: NSRange
        var broken: Bool
    }

    /// A word with a colour of its own.
    struct Span: Equatable {
        var range: NSRange
        var color: UInt32
        var bold, italic, underlined: Bool
    }

    var name: Name
    var text: String
    var number: UInt64
    var selected: NSRange
    var selectedPast: Bool
    var marks: [Mark]
    var spans: [Span]
    /// What somebody looks for.
    var found: [NSRange]
}

extension TextLine {
    /// What's selected is the one that somebody looks for.
    var foundHere: Bool { selected.length > 0 && found.contains(selected) }
}

/// The letters and their sizes, and the page's colours.
struct TextStyle: Equatable {
    var font: NSFont
    /// The width of a letter and the height of a line.
    var cell: CGSize
    var baseline: CGFloat
    var background, foreground, selection, numbers, standIn, found, onFound: NSColor

    init(page: TextPageFfi, family: String, scale: CGFloat) {
        // Each pixel of the DOS screen is a whole number of this one's, or its edges would be soft.
        let pixel = max((CGFloat(page.font_size) * 1.25 * scale / 16).rounded(), 1) / scale
        let words = Self.named(family, size: CGFloat(page.font_size))
        let with = { (traits: [NSFontTraitMask]) in
            page.dos ? Self.dos(size: 16 * pixel)
                : Self.joining(page.ligatures, traits.reduce(words) { NSFontManager.shared.convert($0, toHaveTrait: $1) })
        }
        (font, bold, italic, both) = (with([]), with([.boldFontMask]), with([.italicFontMask]), with([.boldFontMask, .italicFontMask]))
        let advance = ("0" as NSString).size(withAttributes: [.font: font]).width
        let (up, down) = (font.ascender, -font.descender)
        // Whole pixels, so that every line looks the same.
        let height = ((up + down) * 1.3 * scale).rounded() / scale
        cell = CGSize(width: max(advance, 1), height: max(height, 1))
        baseline = (((height - up - down) / 2 + down) * scale).rounded() / scale
        if page.dos {
            // Its lines join: a line is as high as the font.
            cell = CGSize(width: 8 * pixel, height: 16 * pixel)
            baseline = 4 * pixel
        }
        background = NSColor(rgba: page.background)
        foreground = NSColor(rgba: page.foreground)
        selection = NSColor(rgba: page.selection)
        numbers = NSColor(rgba: page.numbers)
        standIn = NSColor(rgba: page.stand_in)
        found = NSColor(rgba: page.found)
        onFound = NSColor(rgba: page.on_found)
    }

    private static let dosFont: CGFont? = CGDataProvider(data: Data(text_dos_font()) as CFData).flatMap(CGFont.init)

    private static func dos(size: CGFloat) -> NSFont {
        guard let dosFont else { return .monospacedSystemFont(ofSize: size, weight: .regular) }
        return CTFontCreateWithGraphicsFont(dosFont, size, nil, nil) as NSFont
    }

    /// The one with this name if it's installed, or the system's own.
    static func font(_ family: String, size: CGFloat, ligatures: Bool) -> NSFont {
        joining(ligatures, named(family, size: size))
    }

    /// Fonts for code join their signs in different ways, and most do it by `calt`, which the attribute for ligatures leaves on. So it's the font itself
    /// that does without, as in editors. Everything that's drawn with it follows then, SwiftUI's words as well.
    private static func joining(_ ligatures: Bool, _ font: NSFont) -> NSFont {
        guard !ligatures else { return font }
        let off = ["liga", "clig", "calt"].map { [kCTFontOpenTypeFeatureTag: $0, kCTFontOpenTypeFeatureValue: 0] as [CFString: Any] }
        let without = CTFontDescriptorCreateWithAttributes([kCTFontFeatureSettingsAttribute: off] as CFDictionary)
        return CTFontCreateCopyWithAttributes(font, font.pointSize, nil, without) as NSFont
    }

    private static func named(_ family: String, size: CGFloat) -> NSFont {
        let own = NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
        guard !family.isEmpty else { return own }
        return NSFontManager.shared.font(withFamily: family, traits: [], weight: 5, size: size) ?? NSFont(name: family, size: size) ?? own
    }

    private let bold, italic, both: NSFont

    func font(bold: Bool, italic: Bool) -> NSFont {
        bold ? (italic ? both : self.bold) : (italic ? self.italic : font)
    }

    func attributes(_ color: NSColor) -> [NSAttributedString.Key: Any] {
        [.font: font, .foregroundColor: color]
    }
}

extension NSColor {
    /// 0xRRGGBBAA
    convenience init(rgba: UInt32) {
        let part = { (shift: UInt32) in CGFloat(rgba >> shift & 0xFF) / 255 }
        self.init(srgbRed: part(24), green: part(16), blue: part(8), alpha: part(0))
    }
}

/// Draws one line, with its number.
final class TextLineLayer: CALayer {
    /// What has to be the same for the picture to stay.
    struct Drawn: Equatable {
        var line: TextLine
        var style: TextStyle
        /// Where the text begins, and how far it's scrolled to the left.
        var left: CGFloat
        var sideways: CGFloat
        /// The number ends here.
        var numberEnd: CGFloat
    }

    var drawn: Drawn? {
        didSet {
            guard drawn != oldValue else { return }
            line = nil
            setNeedsDisplay()
        }
    }
    private var line: CTLine?
    private(set) var times = 0

    override func action(forKey event: String) -> CAAction? { nil }

    /// The line with its letters placed.
    func laidOut() -> CTLine? {
        guard let drawn, line == nil else { return line }
        let style = drawn.style
        let text = NSMutableAttributedString(string: drawn.line.text, attributes: style.attributes(style.foreground))
        for span in drawn.line.spans {
            text.addAttribute(.foregroundColor, value: NSColor(rgba: span.color), range: span.range)
            if span.bold || span.italic {
                text.addAttribute(.font, value: style.font(bold: span.bold, italic: span.italic), range: span.range)
            }
            if span.underlined { text.addAttribute(.underlineStyle, value: NSUnderlineStyle.single.rawValue, range: span.range) }
        }
        for mark in drawn.line.marks { text.addAttribute(.foregroundColor, value: style.standIn, range: mark.range) }
        if drawn.line.foundHere { text.addAttribute(.foregroundColor, value: style.onFound, range: drawn.line.selected) }
        line = CTLineCreateWithAttributedString(text)
        return line
    }

    override func draw(in context: CGContext) {
        guard let drawn, let line = laidOut() else { return }
        let style = drawn.style
        times += 1
        context.setFillColor(style.background.cgColor)
        context.fill(bounds)
        // In a view that counts from the top, letters would stand on their heads.
        if contentsAreFlipped() {
            context.translateBy(x: 0, y: bounds.height)
            context.scaleBy(x: 1, y: -1)
        }
        context.setShouldSmoothFonts(false)
        context.textMatrix = .identity
        if drawn.line.number > 0 {
            let number = NSAttributedString(string: drawn.line.number.formatted(.number.locale(Locale(identifier: "en_US"))), attributes: style.attributes(style.numbers))
            let it = CTLineCreateWithAttributedString(number)
            context.textPosition = CGPoint(x: drawn.numberEnd - CTLineGetTypographicBounds(it, nil, nil, nil), y: style.baseline)
            CTLineDraw(it, context)
        }
        if drawn.sideways > 0 { context.clip(to: CGRect(x: drawn.left - 4, y: 0, width: bounds.width, height: bounds.height)) }
        let begin = drawn.left - drawn.sideways
        for found in drawn.line.found {
            context.setFillColor(style.found.withAlphaComponent(0.35).cgColor)
            for var part in Self.parts(of: line, in: found, past: false, cell: 0) {
                part.origin.x += begin
                part.size.height = bounds.height
                context.fill(part)
            }
        }
        let selected = drawn.line.selected
        if selected.length > 0 || drawn.line.selectedPast {
            context.setFillColor((drawn.line.foundHere ? style.found : style.selection).cgColor)
            for var part in Self.parts(of: line, in: selected, past: drawn.line.selectedPast, cell: style.cell.width) {
                part.origin.x += begin
                part.size.height = bounds.height
                context.fill(part)
            }
        }
        context.textPosition = CGPoint(x: begin, y: style.baseline)
        CTLineDraw(line, context)
    }

    /// Where the selected letters are, from left to right. In a line with Hebrew and English that can be more than one place.
    static func parts(of line: CTLine, in range: NSRange, past: Bool, cell: CGFloat) -> [CGRect] {
        var parts: [CGRect] = []
        for run in CTLineGetGlyphRuns(line) as? [CTRun] ?? [] {
            let own = CTRunGetStringRange(run)
            let from = max(own.location, range.location), to = min(own.location + own.length, range.location + range.length)
            guard from < to else { continue }
            let (a, b) = (CTLineGetOffsetForStringIndex(line, from, nil), CTLineGetOffsetForStringIndex(line, to, nil))
            parts.append(CGRect(x: min(a, b), y: 0, width: abs(b - a), height: 0))
        }
        // A line break shows as a space.
        if past { parts.append(CGRect(x: CTLineGetTypographicBounds(line, nil, nil, nil), y: 0, width: cell, height: 0)) }
        return parts
    }

    /// The letter at `x`, from the line's own beginning.
    func letter(at x: CGFloat) -> Int {
        guard let line = laidOut() else { return 0 }
        return max(0, CTLineGetStringIndexForPosition(line, CGPoint(x: x, y: 0)))
    }
}

final class TextFileView: NSView {
    private let source: TextFileSource
    private var page: TextPageFfi?
    private var style: TextStyle?
    private var seq: UInt64?
    /// Which text it is.
    private var number: UInt64?
    private var lines: [TextLine] = []
    private let paper = CALayer()
    private var drawn: [TextLine.Name: TextLineLayer] = [:]
    private var free: [TextLineLayer] = []
    let bar = TextBar(frame: NSRect(x: 0, y: 0, width: 16, height: 100))
    /// The line on top, and how much of it is above the edge. In a file of gigabytes, the bar doesn't move for a line.
    private var onTop: (TextLine.Name, Float)?
    /// Where the bar comes back for the pointer.
    private var edge: NSTrackingArea?
    private let trouble = TextTroubleView()
    /// How far the lines are scrolled to the left, in points.
    private var sideways: CGFloat = 0
    private(set) var spring = TextSpring()
    private var springs: CADisplayLink?
    private var wheeled: TimeInterval = 0
    /// The mouse is down and selects. Above or below the text it goes on by itself.
    private var selecting: NSEvent?
    private var goesOn: Timer?

    /// The space above the text, for the title bar over it.
    var top: CGFloat = 0 {
        didSet { if top != oldValue { needsLayout = true } }
    }
    private static let space = NSSize(width: 28, height: 18)

    init(source: TextFileSource) {
        self.source = source
        super.init(frame: .zero)
        wantsLayer = true
        layerContentsRedrawPolicy = .never
        layer?.addSublayer(paper)
        paper.masksToBounds = true
        bar.target = self
        bar.action = #selector(barMoved)
        addSubview(bar)
        addSubview(trouble)
        setAccessibilityElement(true)
        setAccessibilityRole(.textArea)
        setAccessibilityLabel("Text")
        tell = { [unowned self] in NSAccessibility.post(element: self, notification: $0) }
    }

    @available(*, unavailable) required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }
    override var isOpaque: Bool { true }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        (style, seq) = (nil, nil)
        needsLayout = true
    }

    override func layout() {
        super.layout()
        seq = nil
        follow()
    }

    /// Whoever wants to know that the text has changed.
    var changed: () -> Void = {}

    /// Draw what the core has now, if it's something else.
    func follow() {
        guard bounds.width > 0, window != nil, source.textSeq != seq else { return }
        // A new size or font changes how much fits, and that can change what there is to draw.
        for _ in 0..<3 {
            seq = source.textSeq
            take(source)
            tellSize(source)
            if source.textSeq == seq { break }
        }
        place()
        changed()
    }

    private func take(_ source: TextFileSource) {
        let page = source.textPage()
        if source.textNumber != number { begin(source.textNumber) }
        self.page = page
        lines = (0..<Int(page.lines)).map(source.textLine)
        let new = TextStyle(page: page, family: source.textFont, scale: scale)
        if new != style { style = new }
        sideways = min(sideways, widest)
        trouble.show(page.lines == 0 ? source.textTrouble : [], color: new.foreground)
    }

    /// Another text, or its other side. Nothing that somebody did to the last one goes on in it: no spring, no speed, and no selecting.
    private func begin(_ new: UInt64) {
        number = new
        spring.rest()
        showSpring()
        (selecting, sideways) = (nil, 0)
        stopGoingOn()
    }

    private var scale: CGFloat { window?.backingScaleFactor ?? 2 }

    /// The lines go from here to the bottom of the window.
    private var paperFrame: CGRect {
        CGRect(x: 0, y: top, width: bounds.width, height: max(bounds.height - top, 0))
    }

    private func tellSize(_ source: TextFileSource) {
        guard let style else { return }
        let room = bounds.width - 2 * Self.space.width
        source.textResize(
            lines: max(paperFrame.height - 2 * Self.space.height, style.cell.height) / style.cell.height,
            columns: max(Int(room / style.cell.width), 8))
    }

    /// Where the text begins: after the line numbers, or in the middle for a DOS screen.
    private var left: CGFloat {
        guard let page, let style else { return Self.space.width }
        let margin = CGFloat(page.margin) * style.cell.width
        let wide = CGFloat(page.measure) * style.cell.width
        let middle = wide > 0 ? max((bounds.width - wide - margin) / 2, Self.space.width) : margin > 0 ? 8 : Self.space.width
        return ((middle + margin) * scale).rounded() / scale
    }

    /// How far the widest line goes past the right edge.
    private var widest: CGFloat {
        guard let page, let style else { return 0 }
        return max(0, CGFloat(page.widest) * style.cell.width + left + Self.space.width - bounds.width)
    }

    private func place() {
        guard let page, let style else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        layer?.backgroundColor = style.background.cgColor
        paper.frame = paperFrame
        let height = style.cell.height
        let first = Self.space.height - (CGFloat(page.off) * height * scale).rounded() / scale
        var old = drawn
        drawn = [:]
        for (i, line) in lines.enumerated() {
            let layer = old.removeValue(forKey: line.name) ?? free.popLast() ?? newLine()
            layer.contentsScale = scale
            layer.frame = CGRect(x: 0, y: first + CGFloat(i) * height, width: bounds.width, height: height)
            layer.drawn = .init(
                line: line, style: style, left: left, sideways: sideways, numberEnd: left - 2 * style.cell.width)
            layer.isHidden = false
            drawn[line.name] = layer
        }
        for layer in old.values {
            layer.isHidden = true
            free.append(layer)
        }
        placeBar(page)
        tellReader()
    }

    // MARK: VoiceOver

    /// The text as it's read aloud, and the state of the text it was made from. Most people never need it, so nothing is made for them.
    private var read: (seq: UInt64, aloud: TextAloud)?
    var aloud: TextAloud {
        let seq = source.textSeq
        if let read, read.seq == seq { return read.aloud }
        let new = source.textAloud()
        read = (seq, new)
        return new
    }
    /// Where VoiceOver went last: a line, and a letter in it.
    var cursor: (line: TextLine.Name, at: Int)?
    /// The line that was the first on the screen when VoiceOver was told last.
    private var told: TextLine.Name?
    /// Whether somebody listens, and how they're told. Tests have their own.
    var listens: () -> Bool = { NSWorkspace.shared.isVoiceOverEnabled }
    var tell: (NSAccessibility.Notification) -> Void = { _ in }

    /// The text has moved or is another one.
    private func tellReader() {
        guard listens() else { return (told, cursor) = (nil, nil) }
        let first = lines.first?.name
        guard first != told else { return }
        told = first
        tell(.valueChanged)
        tell(.selectedTextChanged)
    }

    /// Where the first line on the screen begins, from the top.
    var firstLine: CGFloat { top + Self.space.height - CGFloat(page?.off ?? 0) * (style?.cell.height ?? 0) + spring.over }
    func scroll(lines: CGFloat) { _ = source.textScroll(lines: lines) }

    /// For tests: the size of a letter, where the text begins, and how many lines were drawn so far.
    var cellSize: CGSize? { style?.cell }
    var textLeft: CGFloat { left }
    func drawLines() { paper.sublayers?.forEach { $0.displayIfNeeded() } }
    var linesDrawn: Int { ((paper.sublayers ?? []) as? [TextLineLayer] ?? []).reduce(0) { $0 + $1.times } }

    private func newLine() -> TextLineLayer {
        let line = TextLineLayer()
        line.isOpaque = true
        line.needsDisplayOnBoundsChange = true
        paper.addSublayer(line)
        return line
    }

    // MARK: Scrolling

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        edge.map(removeTrackingArea)
        let new = NSTrackingArea(rect: bar.frame, options: [.mouseEnteredAndExited, .activeInActiveApp], owner: bar)
        addTrackingArea(new)
        edge = new
    }

    private func placeBar(_ page: TextPageFfi) {
        let width = NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
        let place = CGRect(x: bounds.width - width, y: top, width: width, height: bounds.height - top)
        if bar.frame != place {
            bar.frame = place
            updateTrackingAreas()
        }
        let all = page.thumb_size >= 1
        if bar.isHidden != all {
            bar.isHidden = all
            window?.invalidateCursorRects(for: self)
        }
        bar.isEnabled = !all
        bar.knobStyle = style.map { $0.background.brightnessComponent < 0.5 ? .light : .dark } ?? .default
        let way = 1 - page.thumb_size
        bar.set(part: CGFloat(page.thumb_size), at: way > 0 ? min(page.thumb_at / way, 1) : 0)
        let now = lines.first.map { ($0.name, page.off) }
        if let now, onTop.map({ $0 == now }) != true {
            onTop = now
            bar.show()
        }
    }

    @objc private func barMoved() {
        guard let page else { return }
        bar.show()
        switch bar.hitPart {
        case .decrementPage: source.textScroll(lines: -pageOfLines)
        case .incrementPage: source.textScroll(lines: pageOfLines)
        default: source.textScroll(to: bar.doubleValue >= 1 ? 1 : bar.doubleValue * (1 - page.thumb_size))
        }
    }

    private var pageOfLines: CGFloat { max(CGFloat(lines.count) - 3, 1) }

    override func scrollWheel(with event: NSEvent) {
        guard let style else { return }
        let fine = event.hasPreciseScrollingDeltas
        let unit = CGSize(width: fine ? 1 : 3 * style.cell.width, height: fine ? 1 : 3 * style.cell.height)
        let x = event.scrollingDeltaX * unit.width, y = event.scrollingDeltaY * unit.height
        // Along with a scroll down, a finger always goes a little to the side.
        if abs(x) > abs(y), widest > 0 {
            sideways = min(max(sideways - x, 0), widest)
            place()
        } else {
            scroll(by: y, event, line: style.cell.height)
        }
    }

    /// Two fingers pull a text past its end, and it springs back. A wheel stops there, as elsewhere on the Mac.
    private func scroll(by y: CGFloat, _ event: NSEvent, line: CGFloat) {
        let (hand, glide) = (event.phase, event.momentumPhase)
        let height = max(paperFrame.height, 1)
        let since = min(max(event.timestamp - wheeled, 1 / 240), 1 / 30)
        wheeled = event.timestamp
        if hand.contains(.began) || hand.contains(.mayBegin) { spring.touch(height: height) }
        if !glide.isEmpty, spring.ignoresGlide { return }
        var y = y
        if spring.pulled != 0, y != 0 { y = spring.pull(by: y, height: height) }
        if y != 0 {
            let rest = -source.textScroll(lines: -y / line) * line
            if rest != 0, !glide.isEmpty {
                spring.letGo(speed: y / since, at: CACurrentMediaTime())
            } else if rest != 0, !hand.isEmpty {
                _ = spring.pull(by: rest, height: height)
            }
        }
        if hand.contains(.ended) || hand.contains(.cancelled) { spring.letGo(at: CACurrentMediaTime()) }
        showSpring()
    }

    private func showSpring() {
        if paper.bounds.origin.y != -spring.over {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            paper.bounds.origin.y = -spring.over
            CATransaction.commit()
            bar.show()
        }
        if spring.isSpringing, springs == nil {
            springs = displayLink(target: self, selector: #selector(springBack))
            springs?.add(to: .main, forMode: .common)
        } else if !spring.isSpringing {
            springs?.invalidate()
            springs = nil
        }
    }

    @objc private func springBack() {
        _ = spring.move(to: CACurrentMediaTime())
        showSpring()
    }

    // MARK: Selecting

    override func resetCursorRects() {
        let words = bar.isHidden ? paperFrame : paperFrame.divided(atDistance: bar.frame.width, from: .maxXEdge).remainder
        addCursorRect(words, cursor: .iBeam)
        if !bar.isHidden { addCursorRect(bar.frame, cursor: .arrow) }
    }

    /// The line at this place, and the letter in it. Above the first line it's that one's beginning.
    private func place(of event: NSEvent) -> (line: Int, at: Int)? {
        guard let style, page != nil, !lines.isEmpty else { return nil }
        let point = convert(event.locationInWindow, from: nil)
        let line = Int(((point.y - firstLine) / style.cell.height).rounded(.down))
        if line < 0 { return (0, 0) }
        if line >= lines.count { return (lines.count - 1, (lines[lines.count - 1].text as NSString).length) }
        return (line, drawn[lines[line].name]?.letter(at: point.x - left + sideways) ?? 0)
    }

    override func mouseDown(with event: NSEvent) {
        if event.modifierFlags.contains(.control) { return rightMouseDown(with: event) }
        window?.makeFirstResponder(nil)
        guard let place = place(of: event) else { return }
        selecting = event
        source.textPress(line: place.line, at: place.at, clicks: event.clickCount, extend: event.modifierFlags.contains(.shift))
    }

    override func mouseDragged(with event: NSEvent) {
        guard selecting != nil else { return }
        selecting = event
        drag()
        let y = convert(event.locationInWindow, from: nil).y
        let outside = y < top + Self.space.height || y > bounds.height - Self.space.height / 2
        if outside, goesOn == nil {
            goesOn = .scheduledTimer(withTimeInterval: 1 / 30, repeats: true) { [weak self] _ in
                MainActor.assumeIsolated { self?.goOn() }
            }
        } else if !outside {
            stopGoingOn()
        }
    }

    private func drag() {
        guard let event = selecting, let place = place(of: event) else { return }
        source.textDrag(line: place.line, at: place.at)
    }

    /// The mouse is above or below the text: scroll there, faster the farther away it is.
    private func goOn() {
        guard let event = selecting, let style else { return stopGoingOn() }
        let y = convert(event.locationInWindow, from: nil).y
        let above = y - (top + Self.space.height), below = y - (bounds.height - Self.space.height / 2)
        let far = above < 0 ? above : max(below, 0)
        source.textScroll(lines: (far / style.cell.height).clamped(to: -8...8) / 2)
        drag()
    }

    private func stopGoingOn() {
        goesOn?.invalidate()
        goesOn = nil
    }

    override func mouseUp(with event: NSEvent) {
        selecting = nil
        stopGoingOn()
    }

    override func rightMouseDown(with event: NSEvent) { source.textMenu(at: event, in: self) }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil {
            mouseUp(with: NSEvent())
            spring.stop()
            springs?.invalidate()
            springs = nil
        }
    }
}

extension CGFloat {
    func clamped(to range: ClosedRange<CGFloat>) -> CGFloat { Swift.min(Swift.max(self, range.lowerBound), range.upperBound) }
}

/// Why there's no text.
final class TextTroubleView: NSView {
    private let title = NSTextField(labelWithString: ""), more = NSTextField(wrappingLabelWithString: "")

    init() {
        super.init(frame: .zero)
        title.font = .systemFont(ofSize: 17, weight: .semibold)
        more.font = .systemFont(ofSize: 13)
        let stack = NSStackView(views: [title, more])
        stack.orientation = .vertical
        stack.spacing = 6
        stack.translatesAutoresizingMaskIntoConstraints = false
        more.alignment = .center
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: centerXAnchor),
            stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            stack.widthAnchor.constraint(lessThanOrEqualToConstant: 420),
        ])
        autoresizingMask = [.width, .height]
        isHidden = true
    }

    @available(*, unavailable) required init?(coder: NSCoder) { nil }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func show(_ said: [String], color: NSColor) {
        isHidden = said.count < 2
        guard !isHidden else { return }
        if let superview { frame = superview.bounds }
        (title.stringValue, more.stringValue) = (said[0], said[1])
        title.textColor = color
        more.textColor = color.withAlphaComponent(0.7)
    }
}

/// The core's side of it.
@MainActor final class TextFileCore: TextFileSource {
    let core: AppCoreHandle
    private weak var model: CoreModel?

    init(core: AppCoreHandle, model: CoreModel?) {
        self.core = core
        self.model = model
    }

    var textSeq: UInt64 { core.text_seq() }
    var textNumber: UInt64 { core.text_number() }
    func textPage() -> TextPageFfi { core.text_take() }
    func textAloud() -> TextAloud { TextAloud(core.text_aloud()) }
    var textFont: String { core.text_font().toString() }
    var textTrouble: [String] { core.text_trouble().map { $0.as_str().toString() } }

    func textLine(_ line: Int) -> TextLine {
        let at = UInt(line), info = core.text_line(at)
        let marks = core.text_line_marks(at).map { Int($0) }
        var parts: [TextLine.Mark] = []
        for i in stride(from: 0, to: marks.count - marks.count % 3, by: 3) {
            let range = NSRange(location: marks[i], length: marks[i + 1] - marks[i])
            parts.append(.init(range: range, broken: marks[i + 2] == 1))
        }
        let places = core.text_line_found(at).map { Int($0) }
        let found = stride(from: 0, to: places.count - places.count % 2, by: 2).map { NSRange(location: places[$0], length: places[$0 + 1] - places[$0]) }
        let words = Array(core.text_line_spans(at))
        var spans: [TextLine.Span] = []
        for i in stride(from: 0, to: words.count - words.count % 4, by: 4) {
            let range = NSRange(location: Int(words[i]), length: Int(words[i + 1] - words[i])), look = words[i + 3]
            spans.append(.init(range: range, color: words[i + 2], bold: look & 1 > 0, italic: look & 2 > 0, underlined: look & 4 > 0))
        }
        let selected = NSRange(location: Int(info.selected_from), length: Int(info.selected_to - info.selected_from))
        return TextLine(
            name: .init(row: info.row, from: info.from), text: core.text_line_string(at).toString(), number: info.number,
            selected: selected, selectedPast: info.selected_past, marks: parts, spans: spans, found: found)
    }

    func textResize(lines: CGFloat, columns: Int) {
        core.text_resize(Float(lines), UInt32(columns))
        model?.kick()
    }

    /// The core has something to do for the page.
    func kick() { model?.kick() }

    func moved() {
        model?.kick()
        model?.textFile?.follow()
    }

    func textScroll(lines: CGFloat) -> CGFloat {
        let rest = core.text_scroll(Float(lines))
        moved()
        return CGFloat(rest)
    }

    func textScroll(to part: Double) {
        core.text_scroll_to(part)
        moved()
    }

    /// The keys are the viewer's from now on, and no longer the list's in Browse.
    func textTouched() { model?.browse.leave() }

    func textPress(line: Int, at: Int, clicks: Int, extend: Bool) {
        textTouched()
        core.text_press(UInt(line), UInt(at), UInt32(clicks), extend)
        moved()
    }

    func textDrag(line: Int, at: Int) {
        core.text_drag(UInt(line), UInt(at))
        moved()
    }

    // MARK: Looking for something

    /// What the field says about the search.
    struct Search: Equatable {
        var at = 0, count = 0
        var more = false, done = true
        var covered = 1.0

        /// "3 of 41", or how far it has come in a large file.
        /// `part`: only a part of a book is looked through.
        func words(looks: Bool, part: Bool = false) -> String {
            guard looks else { return "" }
            let all = count.formatted(.number) + (more || !done ? "+" : "")
            if count == 0 { return !done ? "\(Int(covered * 100))%" : part ? "Not in this part" : "Not found" }
            return at > 0 ? "\(at.formatted(.number)) of \(all)" : all
        }
    }

    /// The page that's on the screen instead of the source. It looks for words by itself.
    /// The view for pages, which says so itself.
    weak var markdown: MarkdownView?
    private var page: MarkdownView? { core.text_page_number() == 0 ? nil : markdown }

    var search: Search? {
        if let page { return page.search }
        let it = core.text_search()
        return it.looks ? Search(at: Int(it.at), count: Int(it.count), more: it.more, done: it.done, covered: it.covered) : nil
    }

    var findsInAPart: Bool { core.text_finds_in_a_part() }

    /// What the source was last searched for.
    private var sought = ""
    /// What the side on the screen is searched for now.
    var looksFor: String { page?.looksFor ?? (core.text_search().looks ? sought : "") }

    func find(_ what: String) {
        if let page { return page.find(what) }
        sought = what
        core.text_find(what)
        moved()
    }

    /// 1: capitals count. 2: it's a regular expression.
    var findHow: UInt8 { core.text_find_how() }
    func findWrong(_ what: String) -> String { core.text_find_wrong(what).toString() }

    /// The same words, looked for in another way.
    func find(_ what: String, how: UInt8) {
        core.set_text_find_how(how, page == nil ? what : "")
        find(what)
    }

    /// On both sides of a page.
    func endSearch() {
        markdown?.find("")
        sought = ""
        core.text_find("")
        moved()
    }

    func findNext(back: Bool) {
        if let page { return page.findNext(back: back) }
        core.text_find_next(back)
        moved()
    }

    /// The Text tab of the settings.
    var look: TextLook {
        get {
            let it = core.text_settings()
            return TextLook(
                font: textFont, size: Double(it.size), lineNumbers: Int(it.line_numbers), wrap: Int(it.wrap), ligatures: it.ligatures,
                code: Int(core.code_shown()))
        }
        set {
            core.set_text_settings(
                newValue.font,
                TextSettingsFfi(
                    size: Float(newValue.size), line_numbers: UInt8(newValue.lineNumbers), wrap: UInt8(newValue.wrap),
                    ligatures: newValue.ligatures))
            if newValue.code != Int(core.code_shown()) { core.set_code_shown(UInt8(newValue.code)) }
            moved()
        }
    }

    func textMenu(at event: NSEvent, in view: NSView) {
        model?.browse.leave()
        model?.contextMenu(at: event, in: view)
    }
}
