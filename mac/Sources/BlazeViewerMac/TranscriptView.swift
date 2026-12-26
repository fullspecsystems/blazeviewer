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

    private var hasText: Bool { !model.transcript.paragraphs.isEmpty }

    var body: some View {
        VStack(spacing: 0) {
            if hasText { field }
            ZStack(alignment: .bottom) {
                // It stays where it is behind the list.
                TranscriptText(model: model, follows: $follows)
                    .opacity(search.text.isEmpty ? 1 : 0)
                    .accessibilityHidden(!search.text.isEmpty)
                if !hasText {
                    nothingYet
                } else if !search.text.isEmpty {
                    TranscriptList(search: search, go: go)
                } else if !follows, let here = model.transcriptHereTime {
                    back(to: here)
                }
            }
            footer
        }
        .frame(height: height)
        .task { await model.speech.load() }
        .onChange(of: typing) { _, now in model.transcriptTyping = now }
        .onChange(of: model.transcriptSearchAsked) { typing = true }
        .onChange(of: model.transcriptKey) { _, key in act(on: key) }
        .onDisappear { model.transcriptTyping = false }
    }

    private var nothingYet: some View {
        VStack(spacing: 10) {
            Text(model.transcriptStatus).multilineTextAlignment(.center)
            // The file is in a language that macOS hasn't got yet.
            if model.transcriptTrouble, model.speech.download == nil,
                let language = model.speech.language(for: model.speechLanguage), !language.isHere
            {
                Button("Download \(language.name)") { model.chooseSpeechLanguage(language) }
            }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .padding(.horizontal, 24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func back(to time: String) -> some View {
        Button {
            follows = true
        } label: {
            Text("Back to \(time)")
                .font(.callout)
                .monospacedDigit()
                .padding(.horizontal, 12)
                .padding(.vertical, 5)
                .foregroundStyle(.white)
                .background(Color.accentColor, in: Capsule())
        }
        .buttonStyle(.plain)
        .padding(.bottom, 10)
    }

    private var field: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            TextField("Search", text: $search.text)
                .textFieldStyle(.plain)
                .focused($typing)
                .help("Search (⌘F)")
                .onChange(of: search.text) { _, text in search.look(model.findInTranscript(text)) }
                // More has been transcribed since.
                .onChange(of: model.transcript.version) { search.look(model.findInTranscript(search.text), stay: true) }
            if !search.text.isEmpty {
                if let number = search.number { Text(number).monospacedDigit().foregroundStyle(.secondary) }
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
            .disabled(search.places.isEmpty && name != "Clear")
            .help(name)
            .accessibilityLabel(name)
    }

    /// How far it is, and in which language, with which engine.
    private var footer: some View {
        HStack(spacing: 8) {
            Group {
                if let download = model.speech.download {
                    Text("Downloading \(download.name)… \(Int(download.done * 100))%")
                } else if let trouble = model.speech.trouble {
                    Text(trouble)
                } else if !search.text.isEmpty {
                    Text(search.total == 0 ? "Not found" : search.total == 1 ? "1 place" : "\(search.total) places")
                } else if hasText {
                    Text(model.transcriptStatus)
                }
            }
            .monospacedDigit()
            .lineLimit(1)
            Spacer(minLength: 0)
            if !model.speech.list.isEmpty || !model.transcriptTracks.isEmpty { sources }
        }
        .font(.caption)
        .foregroundStyle(.secondary)
        .padding(.horizontal, 16)
        .frame(height: 30)
        .overlay(alignment: .top) {
            GeometryReader { room in
                PanelDivider()
                if let done = model.speech.download?.done ?? model.transcriptProgress {
                    Color.accentColor.frame(width: room.size.width * done, height: 2)
                }
            }
            .frame(height: 2)
        }
    }

    /// Where the text comes from: the film's own subtitles, or the speech in one of the languages.
    private var sources: some View {
        Menu {
            if !model.transcriptTracks.isEmpty {
                Section("Subtitles") {
                    ForEach(model.transcriptTracks.indices, id: \.self) { i in
                        let track = model.transcriptTracks[i]
                        choice(track.name, track.isShown) { model.chooseTranscriptTrack(i) }
                    }
                }
            }
            if model.transcriptTracks.isEmpty {
                languages
            } else if !model.speech.list.isEmpty {
                Section("Transcribe") { languages }
            }
        } label: {
            if let track = model.transcriptTracks.first(where: \.isShown) {
                // "English · SubRip": the kind of file is in the menu.
                Text(track.name.components(separatedBy: " · ")[0])
            } else {
                let language = SpeechLanguages.code(of: model.speechLanguage)
                Text(language.isEmpty ? "Apple" : "\(SpeechLanguages.name(of: language)) · Apple")
            }
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .fixedSize()
        .help("Where the text comes from, and its language")
    }

    @ViewBuilder private var languages: some View {
        let speaks = !model.transcriptTracks.contains(where: \.isShown)
        choice("Automatic", speaks && model.speechLanguageChosen.isEmpty) { model.chooseSpeechLanguage(nil) }
        Divider()
        ForEach(model.speech.list.filter(\.isHere)) { language in
            choice(language.name, speaks && language.tag == model.speechLanguageChosen) { model.chooseSpeechLanguage(language) }
        }
        let others = model.speech.list.filter { !$0.isHere }
        if !others.isEmpty {
            Divider()
            Menu("Download a Language") {
                ForEach(others) { language in Button(language.name) { model.chooseSpeechLanguage(language) } }
            }
            .disabled(model.speech.download != nil)
        }
    }

    private func choice(_ name: String, _ on: Bool, _ act: @escaping () -> Void) -> some View {
        Toggle(name, isOn: Binding(get: { on }, set: { _ in act() }))
    }

    private func go(_ place: Int) {
        search.at = place
        model.goToTranscriptPlace(place)
        follows = true
    }

    /// Keys that the search field has while it's typed in.
    private func act(on key: CoreModel.TranscriptKey?) {
        switch key?.kind {
        case .next: search.step(1)
        case .previous: search.step(-1)
        case .go: if search.places.indices.contains(search.at) { go(search.at) }
        case .leave:
            if search.text.isEmpty { model.focusPhoto() } else { search.clear() }
        case nil: break
        }
    }
}

/// What was looked for, and where it is.
struct TranscriptSearch: Equatable {
    struct Place: Equatable {
        /// The chapter that begins here in the list.
        var heading = ""
        var time = ""
        var before = ""
        var hit = ""
        var after = ""
    }

    var text = ""
    var at = 0
    private(set) var places: [Place] = []
    private(set) var total = 0

    var number: String? { places.isEmpty ? nil : "\(at + 1) of \(total)" }

    /// With `stay`, more of the text has come in, and the place that's chosen should stay that.
    mutating func look(_ found: (total: Int, places: [Place]), stay: Bool = false) {
        let before = places.indices.contains(at) ? places[at] : nil
        (total, places) = found
        let same = { (a: Place) in a.time == before?.time && a.before == before?.before && a.after == before?.after }
        at = stay ? places.firstIndex(where: same) ?? min(at, max(places.count - 1, 0)) : 0
    }

    mutating func step(_ by: Int) {
        guard !places.isEmpty else { return }
        at = (at + by + places.count) % places.count
    }

    mutating func clear() { self = Self() }
}

/// The places by chapter. A click or Return goes there, and the list stays for the next one.
private struct TranscriptList: View {
    let search: TranscriptSearch
    let go: (Int) -> Void

    @Environment(\.colorScheme) private var look

    var body: some View {
        ScrollViewReader { scroll in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(search.places.indices, id: \.self) { i in
                        if !search.places[i].heading.isEmpty {
                            Text(search.places[i].heading)
                                .font(.headline)
                                .padding(.leading, 6)
                                .padding(.top, i == 0 ? 4 : 14)
                                .padding(.bottom, 3)
                        }
                        row(i).id(i)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
            }
            .onChange(of: search.at) { _, at in scroll.scrollTo(at) }
        }
    }

    private func row(_ i: Int) -> some View {
        let place = search.places[i]
        // Yellow can't be read on white.
        let bright = look == .dark ? Color.yellow : Color(red: 0.62, green: 0.38, blue: 0)
        let hit = Text(place.hit).bold().foregroundStyle(bright)
        return HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(place.time)
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .frame(minWidth: 36, alignment: .trailing)
            Text("\(Text(place.before))\(hit)\(Text(place.after))").lineLimit(1)
        }
        .font(.callout)
        .padding(.horizontal, 6)
        .padding(.vertical, 5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.accentColor.opacity(i == search.at ? 0.3 : 0), in: RoundedRectangle(cornerRadius: 6))
        .contentShape(Rectangle())
        .onTapGesture { go(i) }
        .accessibilityAddTraits(.isButton)
    }
}

private struct TranscriptText: NSViewRepresentable {
    let model: CoreModel
    @Binding var follows: Bool

    func makeNSView(context: Context) -> TranscriptScroll {
        let view = TranscriptScroll()
        view.clicked = { [weak model] in model?.goInTranscript($0, $1) }
        view.followed = { follows = $0 }
        return view
    }

    func updateNSView(_ view: TranscriptScroll, context: Context) {
        view.show(model.transcript)
        view.mark(here: model.transcriptHere)
        view.follow(follows)
    }
}

/// The scrolling text. What it's given is compared with what it has, so only new paragraphs are laid out.
final class TranscriptScroll: NSScrollView {
    var clicked: ((Int, Int) -> Void)?
    /// The sentence that's heard has gone out of sight, or has come back.
    var followed: ((Bool) -> Void)?

    private let text = ClickText()
    private var shown = Transcript()
    /// Where each paragraph's own words begin, after its heading and its time.
    private var starts: [Int] = []
    /// And where all of it begins.
    private var tops: [Int] = []
    private var here: Transcript.Place?
    private var follows = true
    private var moving = false
    private var changing = false
    /// What the headings are made for.
    private var width: CGFloat = 0

    override init(frame: NSRect) {
        super.init(frame: frame)
        drawsBackground = false
        hasVerticalScroller = true
        autohidesScrollers = true
        scrollerStyle = .overlay
        automaticallyAdjustsContentInsets = false
        documentView = text
        text.clicked = { [weak self] in self?.click($0) }
        text.widthChanged = { [weak self] in self?.fitHeadings() }
        for name in [NSScrollView.willStartLiveScrollNotification, NSScrollView.didLiveScrollNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(scrolled), name: name, object: self)
        }
    }

    required init?(coder: NSCoder) { nil }

    /// The times at the right of the headings go along with the width.
    private func fitHeadings() {
        // Not while text comes in, which may bring the scroll bar with it.
        guard !changing, text.lineWidth != width else { return }
        width = text.lineWidth
        for (i, paragraph) in shown.paragraphs.enumerated() where !paragraph.heading.isEmpty {
            let head = NSRange(location: tops[i], length: starts[i] - tops[i])
            text.textStorage?.addAttribute(.paragraphStyle, value: Self.heading(first: i == 0, width: width), range: head)
        }
    }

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
        if !moving { setFollows(isInSight) }
    }

    /// Whoever scrolls the sentence out of sight reads elsewhere, until it's back.
    private func setFollows(_ now: Bool) {
        guard now != follows else { return }
        follows = now
        makeRoom()
        followed?(now)
    }

    private var isInSight: Bool {
        guard let range = range(here), let rect = text.place(of: range) else { return true }
        return rect.intersects(contentView.bounds)
    }

    /// For the button that leads back.
    private func makeRoom() { contentInsets.bottom = follows ? 0 : 40 }

    func show(_ transcript: Transcript) {
        guard transcript != shown else { return }
        guard let storage = text.textStorage else { return }
        let (old, new) = (shown.paragraphs, transcript.paragraphs)
        var same = zip(old, new).prefix { $0 == $1 }.count
        // The last one that stays may go on in the new text without a gap, which its spacing depends on.
        same = min(same, max(old.count - 1, 0))
        let anchor = follows ? nil : anchor()
        let from = same < tops.count ? tops[same] : storage.length
        changing = true
        storage.beginEditing()
        storage.deleteCharacters(in: NSRange(location: from, length: storage.length - from))
        starts.removeSubrange(min(same, starts.count)...)
        tops.removeSubrange(min(same, tops.count)...)
        for paragraph in new[same...] {
            tops.append(storage.length)
            storage.append(Self.head(paragraph, first: tops.count == 1, width: width))
            starts.append(storage.length)
            storage.append(Self.body(paragraph.text + "\n"))
        }
        storage.endEditing()
        shown = transcript
        here = nil
        changing = false
        fitHeadings()
        if let anchor { hold(anchor) }
    }

    /// The sentence that's heard.
    func mark(here: Transcript.Place?) {
        guard here != self.here else { return }
        let layout = text.layoutManager
        range(self.here).map { layout?.removeTemporaryAttribute(.backgroundColor, forCharacterRange: $0) }
        self.here = here
        let color = NSColor.controlAccentColor.withAlphaComponent(0.3)
        range(here).map { layout?.addTemporaryAttribute(.backgroundColor, value: color, forCharacterRange: $0) }
        if follows {
            bringIntoView(animated: true)
        } else if isInSight, here != nil {
            // This comes in the middle of SwiftUI's update.
            DispatchQueue.main.async { [weak self] in self?.setFollows(true) }
        }
    }

    func follow(_ follow: Bool) {
        guard follow != follows else { return }
        follows = follow
        makeRoom()
        if follow { bringIntoView(animated: true) }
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
        setFollows(true)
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

    private static func head(_ paragraph: Transcript.Paragraph, first: Bool, width: CGFloat) -> NSAttributedString {
        let time: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: bodyFont.pointSize - 1, weight: .regular),
            .foregroundColor: NSColor.secondaryLabelColor, .paragraphStyle: style(before: first ? 0 : 10, after: 1),
        ]
        guard !paragraph.heading.isEmpty else {
            return NSAttributedString(string: paragraph.time + "\n", attributes: time)
        }
        let head = NSMutableAttributedString(
            string: paragraph.heading,
            attributes: [.font: NSFont.preferredFont(forTextStyle: .headline), .foregroundColor: NSColor.labelColor])
        head.append(NSAttributedString(string: "\t" + paragraph.time + "\n", attributes: time))
        head.addAttribute(
            .paragraphStyle, value: heading(first: first, width: width), range: NSRange(location: 0, length: head.length))
        return head
    }

    /// With the time at the right.
    private static func heading(first: Bool, width: CGFloat) -> NSParagraphStyle {
        let style = style(before: first ? 0 : 18, after: 3)
        style.tabStops = [NSTextTab(textAlignment: .right, location: max(width, 60))]
        return style
    }

    private static func body(_ text: String) -> NSAttributedString {
        NSAttributedString(
            string: text,
            attributes: [.font: bodyFont, .foregroundColor: NSColor.labelColor, .paragraphStyle: style(before: 0, after: 0, lines: 3)])
    }

    private static func style(before: CGFloat, after: CGFloat, lines: CGFloat = 0) -> NSMutableParagraphStyle {
        let style = NSMutableParagraphStyle()
        (style.paragraphSpacingBefore, style.paragraphSpacing, style.lineSpacing) = (before, after, lines)
        return style
    }
}

/// Text that isn't changed, but clicked. A drag still selects.
private final class ClickText: NSTextView {
    var clicked: ((Int) -> Void)?
    /// By the panel, or by a scroll bar that takes room.
    var widthChanged: (() -> Void)?

    override func setFrameSize(_ size: NSSize) {
        let another = size.width != frame.width
        super.setFrameSize(size)
        if another { widthChanged?() }
    }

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

    /// How long a line can be.
    var lineWidth: CGFloat {
        let padding = textContainer?.lineFragmentPadding ?? 0
        return frame.width - 2 * (textContainerInset.width + padding)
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
