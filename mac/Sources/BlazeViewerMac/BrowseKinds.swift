// Which files show where (task #290): for each kind of file a check, which lists it in Browse, and an eye, which lets the viewer stop on it.
// The owner chose this on 2027-01-01. No menu of AppKit's has two things to click in a row, so it's a popover that works as a menu does.

import AppKit
import SwiftUI

/// The button beside the filter. It says so when some files aren't listed, so that nobody wonders where they are.
struct BrowseKindsButton: View {
    let browse: BrowseModel
    @State private var open = false

    var body: some View {
        let only = browse.onlyKind
        Button { open.toggle() } label: {
            HStack(spacing: 4) {
                Image(systemName: "line.3.horizontal.decrease")
                if let only { Text(only.name).lineLimit(1).fixedSize() }
            }
            .font(.callout)
            .foregroundStyle(only != nil || browse.hidesSome ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
            .padding(.horizontal, only == nil ? 9 : 11)
            .frame(height: BrowsePane.bar)
            .background { if only != nil || browse.hidesSome { Capsule().fill(Color.accentColor) } }
            .browseGlass(Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help(only.map { "Listing only \($0.name)" } ?? (browse.hidesSome ? "Some kinds of files aren’t listed" : "Choose which files show where"))
        .accessibilityLabel("Kinds of files")
        .accessibilityValue(only?.name ?? (browse.hidesSome ? "Some aren’t listed" : ""))
        .popover(isPresented: $open, arrowEdge: .bottom) { BrowseKindsList(browse: browse) { open = false } }
    }
}

/// Where the keys are in that list. The rows are All Files and then the kinds.
struct BrowseKindsPlace: Equatable {
    var row = 0
    var eye = false

    enum Key { case up, down, left, right, first, last }

    /// `eyes`: whether each of the rows has an eye.
    mutating func go(_ key: Key, _ eyes: [Bool]) {
        guard !eyes.isEmpty else { return }
        switch key {
        // As in a menu, around the end.
        case .up: row = (row + eyes.count - 1) % eyes.count
        case .down: row = (row + 1) % eyes.count
        case .first: row = 0
        case .last: row = eyes.count - 1
        case .left: eye = false
        case .right: eye = eyes[row]
        }
        // Somebody who goes down the eyes and comes to a row without one is at its check.
        if !eyes[row] { eye = false }
    }

    /// The row whose name begins with what's typed.
    mutating func find(_ typed: String, _ names: [String]) {
        guard let found = names.firstIndex(where: { $0.lowercased().hasPrefix(typed.lowercased()) }) else { return }
        row = found
        eye = false
    }
}

struct BrowseKindsList: View {
    let browse: BrowseModel
    @State var at: BrowseKindsPlace?
    let close: () -> Void
    @State private var typed = ""
    @State private var typedAt = Date.distantPast
    @FocusState private var hasKeys: Bool

    private var kinds: [BrowseKind] { browse.kinds }
    /// `nil` where there's no choosing, as among files from everywhere.
    private var all: Bool? { browse.state.allFiles }
    private var first: Int { all == nil ? 0 : 1 }
    private var eyes: [Bool] { (all == nil ? [] : [false]) + kinds.map { $0.viewed != nil } }
    private var names: [String] { (all == nil ? [] : ["All Files"]) + kinds.map(\.name) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("In the Browser")
                Spacer(minLength: 24)
                if kinds.contains(where: { $0.viewed != nil }) { Text("In the Viewer") }
            }
            .font(.caption)
            .foregroundStyle(.secondary)
            .padding(.horizontal, 8)
            .padding(.bottom, 4)
            .accessibilityHidden(true)
            if let all {
                HStack(spacing: 2) {
                    check(0, "All Files", all && browse.onlyKind == nil, kinds.reduce(0) { $0 + $1.count })
                    noEye
                }
                Divider().padding(.horizontal, 8).padding(.vertical, 4)
            }
            if kinds.isEmpty {
                Text("There are no files here").foregroundStyle(.secondary).padding(8)
            }
            ForEach(Array(kinds.enumerated()), id: \.element.id) { i, kind in
                HStack(spacing: 2) {
                    check(i + first, kind.name, kind.listed, kind.count)
                    if let viewed = kind.viewed { eye(i + first, kind.name, viewed) } else { noEye }
                }
            }
        }
        .padding(8)
        .frame(width: 272)
        .focusable()
        .focusEffectDisabled()
        .focused($hasKeys)
        .background(TakesKeys())
        .onKeyPress(phases: [.down, .repeat], action: press)
        .onAppear { hasKeys = true }
    }

    private var noEye: some View { Color.clear.frame(width: 40, height: 1) }

    private func check(_ row: Int, _ name: String, _ on: Bool, _ count: Int) -> some View {
        let here = at == BrowseKindsPlace(row: row)
        return HStack(spacing: 6) {
            Image(systemName: "checkmark").font(.body.weight(.semibold)).opacity(on ? 1 : 0).frame(width: 16)
            Text(name).lineLimit(1)
            Spacer(minLength: 12)
            Text(count.formatted(.number)).monospacedDigit().foregroundStyle(here ? .white : .secondary)
        }
        .foregroundStyle(here ? .white : .primary)
        .modifier(KindsTarget(here: here) { inside in point(BrowseKindsPlace(row: row), inside) })
        .onTapGesture { act(BrowseKindsPlace(row: row), only: NSEvent.modifierFlags.contains(.option)) }
        .help(row < first ? "List the files that Blaze can’t show as well" : "Option-click to list only \(name)")
        .accessibilityRepresentation {
            Toggle("\(name), in the browser", isOn: Binding(get: { on }, set: { _ in act(BrowseKindsPlace(row: row)) }))
                .accessibilityValue("\(on ? "On" : "Off"), \(count) files")
        }
    }

    private func eye(_ row: Int, _ name: String, _ on: Bool) -> some View {
        let place = BrowseKindsPlace(row: row, eye: true), here = at == place
        return Image(systemName: on ? "eye" : "eye.slash")
            .foregroundStyle(here ? AnyShapeStyle(.white) : on ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
            .frame(width: 24)
            .modifier(KindsTarget(here: here) { inside in point(place, inside) })
            .onTapGesture { act(place) }
            .help(on ? "The viewer stops on \(name). Click to pass over them." : "The viewer passes over \(name). Click to stop on them.")
            .accessibilityRepresentation {
                Toggle("\(name), in the viewer", isOn: Binding(get: { on }, set: { _ in act(place) }))
            }
    }

    private func point(_ place: BrowseKindsPlace, _ inside: Bool) {
        if inside { at = place } else if at == place { at = nil }
    }

    /// A click, or Space.
    private func act(_ place: BrowseKindsPlace, only: Bool = false) {
        if place.row < first { return browse.listAll(!(all ?? false)) }
        guard kinds.indices.contains(place.row - first) else { return }
        let kind = kinds[place.row - first]
        if place.eye { browse.view(kind, kind.viewed != true) } else if only { browse.listOnly(kind) } else { browse.list(kind, !kind.listed) }
    }

    private func press(_ key: KeyPress) -> KeyPress.Result {
        let go: BrowseKindsPlace.Key
        switch key.key {
        case .escape:
            close()
            return .handled
        case .space, .return:
            guard let at else { return .handled }
            act(at, only: key.modifiers.contains(.option))
            // Return is for those who know what they want, as in a menu.
            if key.key == .return { close() }
            return .handled
        case .upArrow: go = .up
        case .downArrow: go = .down
        case .leftArrow: go = .left
        case .rightArrow: go = .right
        case .home: go = .first
        case .end: go = .last
        default: return type(key)
        }
        // The first arrow goes to the top, or from the bottom up.
        if at == nil, go == .up || go == .down {
            at = BrowseKindsPlace(row: go == .up ? max(0, eyes.count - 1) : 0)
        } else {
            var now = at ?? BrowseKindsPlace()
            now.go(go, eyes)
            at = now
        }
        return .handled
    }

    private func type(_ key: KeyPress) -> KeyPress.Result {
        guard key.modifiers.isDisjoint(with: [.command, .control]), let letter = key.characters.first, letter.isLetter || letter.isNumber else {
            return .ignored
        }
        typed = Date.now.timeIntervalSince(typedAt) < 1 ? typed + key.characters : key.characters
        typedAt = .now
        var now = at ?? BrowseKindsPlace()
        now.find(typed, names)
        at = now
        return .handled
    }
}

/// A popover without a text field leaves the keys with the window behind it. This one is a menu, and the arrows are its own.
private struct TakesKeys: NSViewRepresentable {
    final class View: NSView {
        private weak var before: NSWindow?

        override func viewWillMove(toWindow new: NSWindow?) {
            super.viewWillMove(toWindow: new)
            // It closes, and the window behind it has them again.
            if new == nil, window?.isKeyWindow == true { before?.makeKey() }
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            before = NSApp.keyWindow
            DispatchQueue.main.async { window.makeKey() }
        }
    }

    func makeNSView(context: Context) -> View { View() }
    func updateNSView(_ view: View, context: Context) {}
}

/// Something to click in the list, drawn as AppKit draws a menu's items.
private struct KindsTarget: ViewModifier {
    let here: Bool
    let hover: (Bool) -> Void

    func body(content: Content) -> some View {
        content
            .padding(.horizontal, 8)
            .frame(height: 26)
            .background { if here { RoundedRectangle(cornerRadius: 6).fill(Color.accentColor) } }
            .contentShape(Rectangle())
            .onHover(perform: hover)
    }
}
