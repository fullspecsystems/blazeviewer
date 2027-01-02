// Looking for words in a text file (task #173): the field in the corner, as in Safari and Preview. The core does the looking.

import AppKit
import BlazeMacFfi
import Observation
import SwiftUI

@MainActor @Observable final class TextFinder {
    private(set) var shown = false
    /// What somebody looks for. It stays for the next file, but nothing is looked for until the field is there again.
    var words = "" {
        didSet { if words != oldValue, shown { find() } }
    }
    private(set) var search: TextFileCore.Search?
    /// What's wrong with an expression that somebody is still typing. Meanwhile, what was found before stays.
    private(set) var wrong = ""
    /// Only a part of a book is looked through, and that's said.
    private(set) var part = false
    /// The two buttons. They stay as they are until Blaze closes.
    var capitals: Bool { didSet { if capitals != oldValue { look() } } }
    var pattern: Bool { didSet { if pattern != oldValue { look() } } }
    /// Another number whenever the field should have the keyboard.
    private(set) var asked = 0
    /// The field is typed in.
    @ObservationIgnored var typing = false
    @ObservationIgnored private let text: TextFileCore

    init(text: TextFileCore) {
        self.text = text
        (capitals, pattern) = (text.findHow & 1 != 0, text.findHow & 2 != 0)
    }

    /// A button has changed how the words are looked for.
    private func look() {
        text.find(shown ? words : "", how: (capitals ? 1 : 0) | (pattern ? 2 : 0))
        (search, wrong) = (text.search, text.findWrong(words))
    }

    func open() {
        asked += 1
        part = text.findsInAPart
        guard !shown else { return }
        shown = true
        if !words.isEmpty { find() }
    }

    /// A page knows at once what's in it. A plain text says later how far the search has come, and [`follow`] is called then.
    private func find() {
        text.find(words)
        (search, wrong) = (text.search, text.findWrong(words))
    }

    func close() {
        guard shown else { return }
        shown = false
        typing = false
        text.endSearch()
        search = nil
    }

    func next(back: Bool = false) {
        text.findNext(back: back)
        search = text.search
    }

    /// The text has changed: the search may have come further.
    func follow() {
        guard shown else { return }
        if part != text.findsInAPart { part.toggle() }
        // Another file came up, or its other side, and the field is still there. That side can have been searched for something else before.
        if !words.isEmpty, wrong.isEmpty, text.looksFor != words { text.find(words) }
        let now = text.search
        if now != search { search = now }
    }

    /// What a key does while the field is typed in. `nil`: it's the field's own.
    enum Key { case next, previous, close }

    static func key(for name: String, shift: Bool, composing: Bool) -> Key? {
        if composing { return nil }
        return switch name {
        case KeyMap.Name.escape: .close
        case KeyMap.Name.enter, KeyMap.Name.numpadEnter: shift ? .previous : .next
        case KeyMap.Name.down: .next
        case KeyMap.Name.up: .previous
        default: nil
        }
    }

    func press(_ key: Key) {
        switch key {
        case .next: next()
        case .previous: next(back: true)
        case .close: close()
        }
    }
}

struct TextFinderView: View {
    @Bindable var finder: TextFinder
    let close: () -> Void
    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            FinderField(finder: finder)
                .frame(width: 190, height: 24)
                .overlay(alignment: .leading) {
                    if finder.words.isEmpty { Text(finder.part ? "Find in this part" : "Find").foregroundStyle(.tertiary).padding(.leading, 8).allowsHitTesting(false) }
                }
            way("Aa", "Match case", "A and a are different", $finder.capitals)
            way(".*", "Regular expression", "\\d+ finds any number", $finder.pattern)
            Text(said)
                .monospacedDigit()
                .foregroundStyle(.secondary)
                // An expression that isn't finished finds nothing new, and its first wrong sign is red.
                .opacity(finder.wrong.isEmpty ? 1 : 0.4)
                .accessibilityLabel(finder.wrong.isEmpty ? said : finder.wrong)
                .frame(minWidth: 74, alignment: .trailing)
            button("chevron.up", "Previous (⇧⌘G)") { finder.next(back: true) }
            button("chevron.down", "Next (⌘G)") { finder.next() }
            button("xmark", "Close (Esc)", always: true, close)
        }
        .padding(.horizontal, 12)
        .frame(height: 36)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10))
        .overlay { RoundedRectangle(cornerRadius: 10).strokeBorder(.separator, lineWidth: 0.5) }
        .shadow(color: .black.opacity(0.18), radius: 8, y: 2)
        // Behind the buttons' labels, which come over it.
        .background(alignment: .bottomLeading) {
            if !finder.wrong.isEmpty {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.circle.fill").foregroundStyle(.red)
                    Text(finder.wrong)
                }
                .font(.callout)
                .lineLimit(1)
                .padding(.horizontal, 10)
                .frame(height: 26)
                .panelBackground(cornerRadius: 8, opacity: 1)
                .fixedSize()
                .offset(y: 31)
                .allowsHitTesting(false)
                .accessibilityHidden(true) // the count says it
            }
        }
        .onDisappear { finder.typing = false }
    }

    private var said: String { finder.search?.words(looks: !finder.words.isEmpty, part: finder.part) ?? "" }

    /// One of the two ways of looking. It's on when it's in the Mac's accent colour, as in Xcode.
    private func way(_ sign: String, _ name: String, _ such: String, _ on: Binding<Bool>) -> some View {
        Button { on.wrappedValue.toggle() } label: {
            Text(sign)
                .font(.system(size: 12, weight: .semibold, design: sign == ".*" ? .monospaced : .default))
                .foregroundStyle(on.wrappedValue ? Color.accentColor : .secondary)
                .frame(width: 24, height: 22)
                .background(on.wrappedValue ? Color.accentColor.opacity(0.16) : .clear, in: RoundedRectangle(cornerRadius: 5))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .quickLabel("\(name): \(such)")
        .accessibilityLabel(name)
        .accessibilityAddTraits(on.wrappedValue ? [.isToggle, .isSelected] : .isToggle)
    }

    private func button(_ symbol: String, _ name: String, always: Bool = false, _ act: @escaping () -> Void) -> some View {
        Button(action: act) { Image(systemName: symbol).frame(width: 18, height: 22).contentShape(Rectangle()) }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .disabled(!always && (finder.search?.count ?? 0) == 0)
            .quickLabel(name)
            .accessibilityLabel(name)
    }
}

/// What a sign means, below it and soon. The system's own tooltips take seconds, and nobody waits that long to learn what ".*" is (the owner, 2027-01-02).
private struct QuickLabel: ViewModifier {
    let words: String
    @State private var near = false
    @State private var shown = false

    func body(content: Content) -> some View {
        content
            .overlay(alignment: .topTrailing) {
                if shown {
                    Text(words)
                        .font(.callout)
                        .lineLimit(1)
                        .padding(.horizontal, 9)
                        .frame(height: 24)
                        .panelBackground(cornerRadius: 7, opacity: 1)
                        .fixedSize()
                        .offset(y: 34)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                        .transition(.opacity)
                }
            }
            .onHover { near = $0 }
            // Not when the pointer only passes over.
            .task(id: near) {
                if near { try? await Task.sleep(for: .milliseconds(300)) }
                if !Task.isCancelled { withAnimation(.easeOut(duration: 0.1)) { shown = near } }
            }
    }
}

private extension View {
    func quickLabel(_ words: String) -> some View { modifier(QuickLabel(words: words)) }
}

/// Where somebody types what they look for. An expression has the colours that it has in Advanced Rename.
struct FinderField: NSViewRepresentable {
    let finder: TextFinder

    func makeNSView(context: Context) -> PatternScrollView {
        let scroll = PatternScrollView(lines: 1)
        let editor = scroll.editor
        scroll.focusRingType = .none
        editor.setAccessibilityLabel("Find in this text")
        editor.signsOf = { [weak finder] text in finder?.pattern == true ? RenameSpot.all(rename_signs(text, 1, "", true)) : [] }
        editor.show(finder.words)
        editor.changed = { [weak finder] in finder?.words = $0 }
        editor.hasKeys = { [weak finder] in finder?.typing = $0 }
        return scroll
    }

    func updateNSView(_ scroll: PatternScrollView, context: Context) {
        let editor = scroll.editor
        let way = [finder.pattern ? "1" : "0"]
        if editor.paintedWith != way { editor.repaint(with: way) }
        if editor.pattern != finder.words { editor.show(finder.words) }
        guard context.coordinator.asked != finder.asked else { return }
        context.coordinator.asked = finder.asked
        // It's on its window only after this.
        DispatchQueue.main.async {
            guard editor.window?.makeFirstResponder(editor) == true else { return }
            editor.selectAll(nil)
        }
    }

    final class Asked { var asked = -1 }
    func makeCoordinator() -> Asked { Asked() }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: PatternScrollView, context: Context) -> CGSize? {
        CGSize(width: proposal.width ?? 190, height: proposal.height ?? nsView.height)
    }
}
