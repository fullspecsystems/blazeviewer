// Looking for words in a text file (task #173): the field in the corner, as in Safari and Preview. The core does the looking.

import AppKit
import Observation
import SwiftUI

@MainActor @Observable final class TextFinder {
    private(set) var shown = false
    /// What somebody looks for. It stays for the next file, but nothing is looked for until the field is there again.
    var words = "" {
        didSet { if words != oldValue, shown { find() } }
    }
    private(set) var search: TextFileCore.Search?
    /// Another number whenever the field should have the keyboard.
    private(set) var asked = 0
    /// The field is typed in.
    @ObservationIgnored var typing = false
    @ObservationIgnored private let text: TextFileCore

    init(text: TextFileCore) { self.text = text }

    func open() {
        asked += 1
        guard !shown else { return }
        shown = true
        if !words.isEmpty { find() }
    }

    /// A page knows at once what's in it. A plain text says later how far the search has come, and [`follow`] is called then.
    private func find() {
        text.find(words)
        search = text.search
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
        // Another file came up, or its other side, and the field is still there. That side can have been searched for something else before.
        if !words.isEmpty, text.looksFor != words { text.find(words) }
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
    @FocusState private var typing: Bool

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            TextField("Find", text: $finder.words)
                .textFieldStyle(.plain)
                .focused($typing)
                .frame(width: 190)
            Text(finder.search?.words(looks: !finder.words.isEmpty) ?? "")
                .monospacedDigit()
                .foregroundStyle(.secondary)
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
        .onAppear { typing = true }
        .onChange(of: finder.asked) { typing = true }
        .onChange(of: typing) { _, now in finder.typing = now }
        .onDisappear { finder.typing = false }
    }

    private func button(_ symbol: String, _ name: String, always: Bool = false, _ act: @escaping () -> Void) -> some View {
        Button(action: act) { Image(systemName: symbol).frame(width: 18, height: 22).contentShape(Rectangle()) }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .disabled(!always && (finder.search?.count ?? 0) == 0)
            .help(name)
            .accessibilityLabel(name)
    }
}
