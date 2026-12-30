// Browse's address bar (task #380, the owner, 2026-12-29): the folders of the path, each of which leads there. A click beside them, or Finder's
// Shift-Command-G, makes it a field to type or paste a path into, with the folders that fit below it.
//
// The core has the path, the offers and what Return means. Nothing here asks a disk.

import AppKit
import SwiftUI

/// A folder of the path.
struct BrowseStep: Equatable {
    let name, path: String
    /// A click leads there. The last one is where somebody is.
    let opens: Bool
    let isArchive: Bool
}

/// The field, as the core has it.
struct BrowseAddressState: Equatable {
    var open = false
    /// Another number each time it's opened. Then the field gets the text, all of it selected.
    var openings: UInt64 = 0
    var version: UInt64 = 0
    var text = ""
    var offers: [String] = []
    var chosen: Int?
    var trouble = ""
    /// "Looking for this folder…" while a drive takes its time.
    var looking = ""
}

struct BrowseAddress: View {
    let browse: BrowseModel
    /// What's listed is called, when it has no path: an album, or the checked files.
    let title: String

    private static let font = NSFont.systemFont(ofSize: 13)
    private static let strong = NSFont.systemFont(ofSize: 13, weight: .semibold)
    /// The chevron, the button for what doesn't fit, and the room around a name.
    private static let (between, dots, around): (CGFloat, CGFloat, CGFloat) = (11, 24, 10)
    /// The folder at the beginning, and the edges.
    private static let edges: CGFloat = 8 + 20 + 8
    static let row: CGFloat = 26

    private var shape: some InsettableShape { RoundedRectangle(cornerRadius: 8, style: .continuous) }

    var body: some View {
        GeometryReader { room in
            Group {
                if browse.address.open {
                    BrowseAddressField(browse: browse, asked: browse.address.openings).padding(.horizontal, 8)
                } else {
                    names(room.size.width)
                }
            }
            .frame(width: room.size.width, height: BrowsePane.bar, alignment: .leading)
            .overlay(alignment: .topLeading) {
                if browse.address.open {
                    BrowseOffers(browse: browse)
                        .frame(width: max(room.size.width, 150))
                        .offset(y: BrowsePane.bar + 5)
                }
            }
        }
        .frame(minWidth: 60)
        .frame(height: BrowsePane.bar)
        .background { shape.fill(.quaternary.opacity(0.55)) }
        .overlay { if browse.address.open { shape.strokeBorder(Color.accentColor, lineWidth: 2).allowsHitTesting(false) } }
    }

    // MARK: The names

    @ViewBuilder private func names(_ width: CGFloat) -> some View {
        let steps = browse.steps
        let hidden = Self.hidden(steps.map(\.name), into: width - Self.edges)
        HStack(spacing: 0) {
            if !steps.isEmpty {
                Image(nsImage: BrowseIcon.folder).resizable().frame(width: 17, height: 17).padding(.trailing, 1).accessibilityHidden(true)
            }
            if hidden > 0 {
                more(Array(steps.prefix(hidden)))
                chevron
            }
            ForEach(Array(steps.enumerated().dropFirst(hidden)), id: \.offset) { i, step in
                if step.opens {
                    Button { browse.goAbove(step.path) } label: { Text(step.name).lineLimit(1) }
                        .buttonStyle(StepStyle())
                        .fixedSize()
                        .help("Go to “\(step.name)”")
                    if i < steps.count - 1 { chevron }
                } else {
                    // An archive that somebody is in a folder of is a step, too, and leads nowhere.
                    here(step.name)
                    if i < steps.count - 1 { chevron }
                }
            }
            if steps.isEmpty { here(title) }
            Spacer(minLength: 0)
        }
        .padding(.leading, 8)
        .padding(.trailing, 4)
        .frame(width: width, height: BrowsePane.bar, alignment: .leading)
        .contentShape(shape)
        .onTapGesture { browse.openAddress() }
        .textPointer(true)
        .help(steps.last.map { $0.path.isEmpty ? $0.name : $0.path } ?? title)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Path")
        .accessibilityAction(named: "Go to Folder…") { browse.openAddress() }
    }

    private func here(_ name: String) -> some View {
        Text(name).font(.system(size: 13, weight: .semibold)).lineLimit(1).truncationMode(.middle).padding(.horizontal, Self.around / 2)
    }

    private var chevron: some View {
        Image(systemName: "chevron.right")
            .font(.system(size: 8, weight: .bold))
            .foregroundStyle(.tertiary)
            .frame(width: Self.between)
            .accessibilityHidden(true)
    }

    /// The folders that there's no room for, the nearest first, as a menu behind an ellipsis.
    private func more(_ steps: [BrowseStep]) -> some View {
        Menu {
            ForEach(Array(steps.enumerated().reversed()), id: \.offset) { _, step in
                Button { browse.goAbove(step.path) } label: {
                    Label { Text(step.name) } icon: { Image(systemName: "folder") }
                }
                .disabled(!step.opens)
            }
        } label: {
            Image(systemName: "ellipsis").font(.system(size: 12, weight: .semibold))
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .frame(width: Self.dots)
        .help("Folders above these")
        .accessibilityLabel("Folders above these")
    }

    private struct StepStyle: ButtonStyle {
        func makeBody(configuration: Configuration) -> some View { Step(configuration: configuration) }

        /// Under the pointer it shows that it's a button. A style itself can't know where that is.
        private struct Step: View {
            let configuration: Configuration
            @State private var pointed = false

            var body: some View {
                configuration.label
                    .font(.system(size: 13))
                    .padding(.horizontal, BrowseAddress.around / 2)
                    .frame(height: 21)
                    .background {
                        RoundedRectangle(cornerRadius: 5)
                            .fill(.primary.opacity(configuration.isPressed ? 0.18 : pointed ? 0.1 : 0))
                    }
                    .contentShape(Rectangle())
                    .onHover { pointed = $0 }
                    .textPointer(false)
            }
        }
    }

    /// How many of the first folders don't fit. The last one always stays, shortened if it must be, and what's near it is worth more than what's far.
    static func hidden(_ names: [String], into width: CGFloat) -> Int {
        func wide(_ i: Int) -> CGFloat {
            let font = i == names.count - 1 ? strong : font
            return ceil((names[i] as NSString).size(withAttributes: [.font: font]).width) + around
        }
        guard var first = names.indices.last else { return 0 }
        var used = wide(first)
        while first > 0 {
            let more = wide(first - 1) + between
            // Whatever is left out needs the ellipsis.
            let dots = first - 1 > 0 ? Self.dots + between : 0
            if used + more + dots > width { break }
            used += more
            first -= 1
        }
        return first
    }
}

extension View {
    /// The pointer for text beside the names, because a click there is for typing, and the arrow on what's a button.
    @ViewBuilder fileprivate func textPointer(_ on: Bool) -> some View {
        if #available(macOS 15, *) { pointerStyle(on ? .horizontalText : .default) } else { self }
    }
}

/// A class of its own, for `CoreModel.forward` to know it by.
final class BrowseAddressText: NSTextField {}

/// The text itself. The core hears of every letter and never writes over it, but for Tab.
private struct BrowseAddressField: NSViewRepresentable {
    let browse: BrowseModel
    /// Read here, so that SwiftUI comes back with another opening.
    let asked: UInt64

    func makeCoordinator() -> Coordinator { Coordinator(browse) }

    func makeNSView(context: Context) -> BrowseAddressText {
        let field = BrowseAddressText()
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.font = .systemFont(ofSize: 13)
        field.placeholderString = "Type or paste a path"
        field.setAccessibilityLabel("Path")
        field.usesSingleLineMode = true
        field.cell?.isScrollable = true
        field.cell?.wraps = false
        field.delegate = context.coordinator
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return field
    }

    func updateNSView(_ field: BrowseAddressText, context: Context) {
        guard context.coordinator.opening != asked else { return }
        context.coordinator.opening = asked
        field.stringValue = browse.address.text
        // It gets its window only after this.
        DispatchQueue.main.async {
            field.window?.makeFirstResponder(field)
            field.currentEditor()?.selectAll(nil)
        }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextFieldDelegate {
        private let browse: BrowseModel
        var opening: UInt64?

        init(_ browse: BrowseModel) { self.browse = browse }

        func controlTextDidChange(_ note: Notification) {
            guard let field = note.object as? NSTextField else { return }
            browse.addressTyped(field.stringValue)
        }

        /// A click somewhere else puts the names back.
        func controlTextDidEndEditing(_ note: Notification) {
            let was = opening
            DispatchQueue.main.async { [weak self] in
                guard let self, self.opening == was, browse.address.open, (note.object as? NSTextField)?.currentEditor() == nil else { return }
                browse.closeAddress()
            }
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
            switch command {
            case #selector(NSResponder.moveDown(_:)): browse.addressMove(back: false)
            case #selector(NSResponder.moveUp(_:)): browse.addressMove(back: true)
            case #selector(NSResponder.insertTab(_:)):
                if let text = browse.addressComplete() {
                    textView.string = text
                    textView.setSelectedRange(NSRange(location: (text as NSString).length, length: 0))
                }
            case #selector(NSResponder.insertNewline(_:)): browse.addressGo()
            case #selector(NSResponder.cancelOperation(_:)):
                browse.closeAddress()
                browse.takeKeys()
            default: return false
            }
            return true
        }
    }
}

/// The folders that begin like what was typed, or why Return led nowhere.
private struct BrowseOffers: View {
    let browse: BrowseModel

    var body: some View {
        let address = browse.address
        if !address.trouble.isEmpty {
            Label(address.trouble, systemImage: "exclamationmark.triangle.fill")
                .foregroundStyle(.orange)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(10)
                .modifier(Card())
        } else if !address.looking.isEmpty {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(address.looking).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(10)
            .modifier(Card())
        } else if !address.offers.isEmpty {
            ScrollViewReader { scroll in
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(Array(address.offers.enumerated()), id: \.offset) { i, name in row(i, name, i == address.chosen).id(i) }
                    }
                }
                .frame(height: CGFloat(min(address.offers.count, 8)) * BrowseAddress.row)
                .onChange(of: address.chosen) { _, now in if let now { scroll.scrollTo(now) } }
            }
            .padding(5)
            .modifier(Card())
        }
    }

    private func row(_ i: Int, _ name: String, _ chosen: Bool) -> some View {
        Button { browse.addressPick(i) } label: {
            HStack(spacing: 6) {
                Image(nsImage: BrowseIcon.folder).resizable().frame(width: 17, height: 17)
                Text(name).lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 4)
                if chosen { Text("⇥ or ↩").font(.callout).opacity(0.8).fixedSize().accessibilityHidden(true) }
            }
            .padding(.horizontal, 7)
            .frame(height: BrowseAddress.row)
            .foregroundStyle(chosen ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
            .background { if chosen { RoundedRectangle(cornerRadius: 5).fill(Color.accentColor) } }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }

    private struct Card: ViewModifier {
        func body(content: Content) -> some View {
            let shape = RoundedRectangle(cornerRadius: 9, style: .continuous)
            content
                .background { shape.fill(Color(nsColor: .controlBackgroundColor)) }
                .overlay { shape.strokeBorder(Color(nsColor: .separatorColor)) }
                .shadow(color: .black.opacity(0.25), radius: 8, y: 3)
        }
    }
}
