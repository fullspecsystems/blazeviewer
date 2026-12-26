// The Transcript tab (task #293): what's said in a film or a recording, to read and to find one's way with. A
// click on a word goes there, and the sentence that's heard is marked and kept in view, until somebody scrolls
// away. The core has the text and the times (`transcript_tab.rs`).
//
// The text is in one NSTextView, since it can be as long as a book, is selected across paragraphs, and only
// grows at its end most of the time.

import AppKit
import SwiftUI

struct Transcript: Equatable {
    struct Paragraph: Equatable {
        var heading: String
        var time: String
        var text: String
    }

    /// A place in a paragraph, in UTF-16.
    struct Place: Equatable {
        var paragraph: Int
        var range: NSRange
    }

    var version: UInt64 = 0
    var paragraphs: [Paragraph] = []

    static func == (a: Self, b: Self) -> Bool { a.version == b.version }
}

struct TranscriptView: View {
    let model: CoreModel
    let height: CGFloat

    @State private var search = TranscriptSearch()
    @State private var follows = true
    @FocusState private var typing: Bool

    var body: some View {
        VStack(spacing: 0) {
            if !model.transcript.paragraphs.isEmpty { field }
            ZStack(alignment: .bottom) {
                if model.transcript.paragraphs.isEmpty {
                    Text(model.transcriptStatus)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    TranscriptText(model: model, search: search, follows: $follows)
                    if !follows, let here = model.transcriptHereTime {
                        Button {
                            follows = true
                        } label: {
                            Label("Back to \(here)", systemImage: "location.fill")
                                .font(.callout)
                                .padding(.horizontal, 12)
                                .padding(.vertical, 5)
                                .foregroundStyle(.white)
                                .background(Color.accentColor, in: Capsule())
                        }
                        .buttonStyle(.plain)
                        .padding(.bottom, 10)
                    }
                }
            }
            if !model.transcript.paragraphs.isEmpty {
                PanelDivider()
                Text(model.transcriptStatus)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .frame(height: 28)
            }
        }
        .frame(height: height)
        .onChange(of: typing) { _, now in model.transcriptTyping = now }
        .onChange(of: model.transcriptSearchAsked) { typing = true }
        .onChange(of: model.transcriptKey) { _, key in act(on: key) }
        .onDisappear { model.transcriptTyping = false }
    }

    private var field: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            TextField("Search", text: $search.text)
                .textFieldStyle(.plain)
                .focused($typing)
                .onChange(of: search.text) { _, text in search.look(model.findInTranscript(text)) }
                // More has been transcribed since.
                .onChange(of: model.transcript.version) { search.look(model.findInTranscript(search.text), stay: true) }
            if !search.text.isEmpty {
                Text(search.count).monospacedDigit().foregroundStyle(.secondary)
                button("chevron.up", "Previous", { search.step(-1) })
                button("chevron.down", "Next", { search.step(1) })
                button("xmark.circle.fill", "Clear", { search.clear() })
            }
        }
        .font(.callout)
        .padding(.horizontal, 8)
        .frame(height: 26)
        .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 7))
        .padding(.horizontal, 12)
        .padding(.top, 10)
        .padding(.bottom, 4)
    }

    private func button(_ symbol: String, _ name: String, _ act: @escaping () -> Void) -> some View {
        Button(action: act) { Image(systemName: symbol) }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .disabled(search.places.isEmpty && symbol != "xmark.circle.fill")
            .help(name)
            .accessibilityLabel(name)
    }

    /// Keys that the search field has while it's typed in.
    private func act(on key: CoreModel.TranscriptKey?) {
        switch key?.kind {
        case .next: search.step(1)
        case .previous: search.step(-1)
        case .leave:
            if search.text.isEmpty { model.focusPhoto() } else { search.clear() }
        case nil: break
        }
    }
}

/// What was looked for, and where it is.
struct TranscriptSearch: Equatable {
    var text = ""
    private(set) var places: [Transcript.Place] = []
    private(set) var at = 0

    var current: Transcript.Place? { places.indices.contains(at) ? places[at] : nil }
    var count: String { places.isEmpty ? "None" : "\(at + 1) of \(places.count)" }

    mutating func look(_ found: [Transcript.Place], stay: Bool = false) {
        let before = current
        places = found
        at = stay ? found.firstIndex { $0 == before } ?? min(at, max(found.count - 1, 0)) : 0
    }

    mutating func step(_ by: Int) {
        guard !places.isEmpty else { return }
        at = (at + by + places.count) % places.count
    }

    mutating func clear() { self = Self() }
}

private struct TranscriptText: NSViewRepresentable {
    let model: CoreModel
    let search: TranscriptSearch
    @Binding var follows: Bool

    func makeNSView(context: Context) -> TranscriptScroll {
        let view = TranscriptScroll()
        view.clicked = { [weak model] in model?.goInTranscript($0, $1) }
        view.scrolledAway = { follows = false }
        return view
    }

    func updateNSView(_ view: TranscriptScroll, context: Context) {
        view.show(model.transcript)
        view.mark(here: model.transcriptHere, found: search.places, current: search.current)
        view.follow(follows)
    }
}

/// The scrolling text. What it's given is compared with what it has, so only new paragraphs are laid out.
final class TranscriptScroll: NSScrollView {
    var clicked: ((Int, Int) -> Void)?
    var scrolledAway: (() -> Void)?

    private let text = ClickText()
    private var shown = Transcript()
    /// Where each paragraph's own words begin, after its heading and its time.
    private var starts: [Int] = []
    /// And where all of it begins.
    private var tops: [Int] = []
    private var here: Transcript.Place?
    private var found: [Transcript.Place] = []
    private var current: Transcript.Place?
    private var follows = true
    private var moving = false

    override init(frame: NSRect) {
        super.init(frame: frame)
        drawsBackground = false
        hasVerticalScroller = true
        autohidesScrollers = true
        scrollerStyle = .overlay
        documentView = text
        text.clicked = { [weak self] in self?.click($0) }
        for name in [NSScrollView.willStartLiveScrollNotification, NSScrollView.didLiveScrollNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(scrolled), name: name, object: self)
        }
    }

    required init?(coder: NSCoder) { nil }

    override func setFrameSize(_ size: NSSize) {
        let wider = size.width != frame.width
        super.setFrameSize(size)
        if wider { bringIntoView(animated: false) }
    }

    /// A wheel without phases, on an ordinary mouse, sends no live scroll.
    override func scrollWheel(with event: NSEvent) {
        super.scrollWheel(with: event)
        if event.phase == [], event.momentumPhase == [], event.scrollingDeltaY != 0 { scrolled() }
    }

    @objc private func scrolled() {
        guard follows, !moving else { return }
        follows = false
        scrolledAway?()
    }

    func show(_ transcript: Transcript) {
        guard transcript != shown else { return }
        guard let storage = text.textStorage else { return }
        let (old, new) = (shown.paragraphs, transcript.paragraphs)
        var same = zip(old, new).prefix { $0 == $1 }.count
        // The last one that stays may go on in the new text without a gap, which its spacing depends on.
        same = min(same, max(old.count - 1, 0))
        let anchor = follows ? nil : anchor()
        let from = same < tops.count ? tops[same] : storage.length
        storage.beginEditing()
        storage.deleteCharacters(in: NSRange(location: from, length: storage.length - from))
        starts.removeSubrange(min(same, starts.count)...)
        tops.removeSubrange(min(same, tops.count)...)
        for paragraph in new[same...] {
            tops.append(storage.length)
            storage.append(Self.head(paragraph, first: tops.count == 1))
            starts.append(storage.length)
            storage.append(Self.body(paragraph.text + "\n"))
        }
        storage.endEditing()
        shown = transcript
        (here, found, current) = (nil, [], nil)
        if let anchor { hold(anchor) }
    }

    /// The sentence that's heard, and what was looked for.
    func mark(here: Transcript.Place?, found: [Transcript.Place], current: Transcript.Place?) {
        let layout = text.layoutManager
        if here != self.here {
            range(self.here).map { layout?.removeTemporaryAttribute(.backgroundColor, forCharacterRange: $0) }
            self.here = here
            repaint()
            if follows { bringIntoView(animated: true) }
        }
        if found != self.found || current != self.current {
            for place in self.found { range(place).map { layout?.removeTemporaryAttribute(.backgroundColor, forCharacterRange: $0) } }
            let moved = current != self.current
            (self.found, self.current) = (found, current)
            repaint()
            if moved, let current {
                if follows { follows = false; DispatchQueue.main.async { [weak self] in self?.scrolledAway?() } }
                bring(current, animated: true)
            }
        }
    }

    func follow(_ follow: Bool) {
        guard follow != follows else { return }
        follows = follow
        if follow { bringIntoView(animated: true) }
    }

    private func repaint() {
        let layout = text.layoutManager
        let paint = { (place: Transcript.Place, color: NSColor) in
            guard let range = self.range(place) else { return }
            layout?.addTemporaryAttribute(.backgroundColor, value: color, forCharacterRange: range)
        }
        if let here { paint(here, .controlAccentColor.withAlphaComponent(0.3)) }
        for place in found { paint(place, .systemYellow.withAlphaComponent(place == current ? 0.65 : 0.3)) }
    }

    private func range(_ place: Transcript.Place?) -> NSRange? {
        guard let place, starts.indices.contains(place.paragraph) else { return nil }
        let range = NSRange(location: starts[place.paragraph] + place.range.location, length: place.range.length)
        return NSMaxRange(range) <= text.textStorage?.length ?? 0 ? range : nil
    }

    private func click(_ index: Int) {
        guard let paragraph = tops.lastIndex(where: { $0 <= index }) else { return }
        // Its heading and its time lead to its beginning.
        clicked?(paragraph, max(index - starts[paragraph], 0))
        follows = true
    }

    private func bringIntoView(animated: Bool) {
        if follows, let here { bring(here, animated: animated) }
    }

    /// To the upper third, unless it's in sight already.
    private func bring(_ place: Transcript.Place, animated: Bool) {
        guard let range = range(place), let rect = text.place(of: range) else { return }
        let sight = contentView.bounds
        guard rect.minY < sight.minY + 8 || rect.maxY > sight.maxY - 40 else { return }
        let most = max(text.frame.height - sight.height, 0)
        go(to: min(max(rect.minY - sight.height / 3, 0), most), animated: animated && sight.height > 0)
    }

    private func go(to y: CGFloat, animated: Bool) {
        let point = NSPoint(x: 0, y: y)
        guard animated, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else {
            contentView.scroll(to: point)
            return reflectScrolledClipView(contentView)
        }
        moving = true
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.3
            contentView.animator().setBoundsOrigin(point)
        } completionHandler: { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.moving = false
                self.reflectScrolledClipView(self.contentView)
            }
        }
    }

    // Text that comes in above what somebody reads mustn't push that away.

    private func anchor() -> (text: String, offset: CGFloat)? {
        let top = contentView.bounds.minY
        guard let index = text.index(at: NSPoint(x: 20, y: top + 4)),
            let paragraph = tops.lastIndex(where: { $0 <= index }),
            let rect = text.place(of: NSRange(location: starts[paragraph], length: 1))
        else { return nil }
        return (shown.paragraphs[paragraph].text, rect.minY - top)
    }

    private func hold(_ anchor: (text: String, offset: CGFloat)) {
        guard let paragraph = shown.paragraphs.firstIndex(where: { $0.text.hasPrefix(anchor.text) }),
            let rect = text.place(of: NSRange(location: starts[paragraph], length: 1))
        else { return }
        go(to: max(rect.minY - anchor.offset, 0), animated: false)
    }

    private static let bodyFont = NSFont.preferredFont(forTextStyle: .callout)

    private static func head(_ paragraph: Transcript.Paragraph, first: Bool) -> NSAttributedString {
        let time: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: bodyFont.pointSize - 1, weight: .regular),
            .foregroundColor: NSColor.secondaryLabelColor, .paragraphStyle: style(before: first ? 0 : 10, after: 1),
        ]
        guard !paragraph.heading.isEmpty else {
            return NSAttributedString(string: paragraph.time + "\n", attributes: time)
        }
        let heading = NSMutableAttributedString(
            string: paragraph.heading + "\n",
            attributes: [
                .font: NSFont.preferredFont(forTextStyle: .headline), .foregroundColor: NSColor.labelColor,
                .paragraphStyle: style(before: first ? 0 : 18, after: 1),
            ])
        var below = time
        below[.paragraphStyle] = style(before: 0, after: 1)
        heading.append(NSAttributedString(string: paragraph.time + "\n", attributes: below))
        return heading
    }

    private static func body(_ text: String) -> NSAttributedString {
        NSAttributedString(
            string: text,
            attributes: [.font: bodyFont, .foregroundColor: NSColor.labelColor, .paragraphStyle: style(before: 0, after: 0, lines: 3)])
    }

    private static func style(before: CGFloat, after: CGFloat, lines: CGFloat = 0) -> NSParagraphStyle {
        let style = NSMutableParagraphStyle()
        (style.paragraphSpacingBefore, style.paragraphSpacing, style.lineSpacing) = (before, after, lines)
        return style
    }
}

/// Text that isn't changed, but clicked. A drag still selects.
private final class ClickText: NSTextView {
    var clicked: ((Int) -> Void)?

    convenience init() {
        let (storage, layout) = (NSTextStorage(), RoundMarks())
        storage.addLayoutManager(layout)
        // Only what's in sight is laid out: 16 ms instead of 0.8 s for ten hours of an audiobook.
        layout.allowsNonContiguousLayout = true
        let room = NSTextContainer(size: NSSize(width: 100, height: CGFloat.greatestFiniteMagnitude))
        room.widthTracksTextView = true
        layout.addTextContainer(room)
        self.init(frame: NSRect(x: 0, y: 0, width: 100, height: 100), textContainer: room)
        (isEditable, isSelectable, drawsBackground, isRichText) = (false, true, false, false)
        (isVerticallyResizable, isHorizontallyResizable, autoresizingMask) = (true, false, .width)
        minSize = .zero
        maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        textContainerInset = NSSize(width: 11, height: 10)
        setAccessibilityLabel("Transcript")
        // The panel is behind it.
        storage.delegate = nil
    }

    override func mouseDown(with event: NSEvent) {
        super.mouseDown(with: event)  // until the button is up again
        guard event.clickCount == 1, selectedRange().length == 0,
            let index = index(at: convert(event.locationInWindow, from: nil))
        else { return }
        clicked?(index)
    }

    override func resetCursorRects() { addCursorRect(visibleRect, cursor: .pointingHand) }

    func index(at point: NSPoint) -> Int? {
        guard let layoutManager, let textContainer, let length = textStorage?.length, length > 0 else { return nil }
        let origin = textContainerOrigin
        let inside = NSPoint(x: point.x - origin.x, y: point.y - origin.y)
        layoutManager.ensureLayout(forBoundingRect: NSRect(origin: inside, size: NSSize(width: 1, height: 1)), in: textContainer)
        return min(layoutManager.characterIndex(for: inside, in: textContainer, fractionOfDistanceBetweenInsertionPoints: nil), length - 1)
    }

    func place(of range: NSRange) -> NSRect? {
        guard let layoutManager, let textContainer else { return nil }
        let glyphs = layoutManager.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
        let rect = layoutManager.boundingRect(forGlyphRange: glyphs, in: textContainer)
        return rect.offsetBy(dx: textContainerOrigin.x, dy: textContainerOrigin.y)
    }
}

/// Backgrounds with round corners.
private final class RoundMarks: NSLayoutManager {
    override func fillBackgroundRectArray(
        _ rects: UnsafePointer<NSRect>, count: Int, forCharacterRange range: NSRange, color: NSColor
    ) {
        color.setFill()
        for rect in UnsafeBufferPointer(start: rects, count: count) where rect.width > 0 {
            NSBezierPath(roundedRect: rect.insetBy(dx: -2, dy: 0), xRadius: 4, yRadius: 4).fill()
        }
    }
}
