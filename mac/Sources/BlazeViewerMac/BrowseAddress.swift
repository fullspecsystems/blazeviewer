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

    static let font = NSFont.systemFont(ofSize: 13)
    /// The room at the edges. The folder in front has its own, and it's there in the field, too.
    static let edge: CGFloat = 8
    private static let icon: CGFloat = 17 + 6
    /// The button for what doesn't fit.
    private static let dots: CGFloat = 20
    static let row: CGFloat = 26

    private var shape: some InsettableShape { RoundedRectangle(cornerRadius: 8, style: .continuous) }

    var body: some View {
        GeometryReader { room in
            Group {
                if browse.address.open {
                    HStack(spacing: 0) {
                        folder
                        BrowseAddressField(browse: browse, asked: browse.address.openings).clipped() // or a long path goes under the folder
                    }
                    .padding(.leading, Self.edge)
                    .padding(.trailing, Self.edge - BrowseAddressCell.end)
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

    private var folder: some View {
        Image(nsImage: BrowseIcon.folder).resizable().frame(width: 17, height: 17).padding(.trailing, Self.icon - 17).accessibilityHidden(true)
    }

    /// Every name is where it is in the field, so that a click changes nothing but the frame, the caret, and chevrons into slashes (the owner, 2026-12-30:
    /// "finder-like and mac-assed, just less layout shift"). What doesn't fit is cut off at the beginning, as in the field, which shows its end.
    @ViewBuilder private func names(_ width: CGFloat) -> some View {
        let steps = browse.steps
        let path = Self.pieces(steps)
        let room = width - 2 * Self.edge - Self.icon
        let hidden = Self.hidden(path, into: room)
        let long = Self.end(path)
        let over = max(0, long - room)
        HStack(spacing: 0) {
            if steps.isEmpty {
                Text(title).lineLimit(1).truncationMode(.middle)
            } else {
                let before = over > 0 ? Self.dots : 0
                folder
                if over > 0 { more(steps.prefix(steps.count - path.count + hidden).reversed()) }
                ZStack(alignment: .leading) {
                    ForEach(Array(path.enumerated()), id: \.offset) { i, piece in
                        if let chevron = piece.chevron { self.chevron.offset(x: chevron - Self.between / 2) }
                        name(piece, last: i == path.count - 1, from: over + before)
                    }
                }
                .frame(width: long, alignment: .leading)
                .frame(width: max(0, room - before), alignment: over > 0 ? .trailing : .leading)
                .mask { fade(over > 0) }
            }
            Spacer(minLength: 0)
        }
        .font(Font(Self.font))
        .padding(.horizontal, Self.edge)
        .frame(width: width, height: BrowsePane.bar, alignment: .leading)
        .contentShape(shape)
        .onTapGesture { browse.openAddress() }
        .textPointer(true)
        .help(steps.last.map { $0.path.isEmpty ? $0.name : $0.path } ?? title)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Path")
        .accessibilityAction(named: "Go to Folder…") { browse.openAddress() }
    }

    /// Where the text is cut off it fades out. Everywhere else it may reach over its own edges, as the buttons do.
    private func fade(_ cut: Bool) -> some View {
        HStack(spacing: 0) {
            if cut { LinearGradient(colors: [.clear, .black], startPoint: .leading, endPoint: .trailing).frame(width: 8) }
            Color.black
        }
        .padding(.leading, cut ? 0 : -Self.edge)
        .padding(.trailing, -Self.edge)
    }

    private var chevron: some View {
        Image(systemName: "chevron.right")
            .font(.system(size: 8, weight: .bold))
            .foregroundStyle(.tertiary)
            .frame(width: Self.between)
            .accessibilityHidden(true)
    }

    /// `from`: where the text that can be seen begins. A folder that's cut off is a button as far as it can be seen.
    @ViewBuilder private func name(_ piece: Piece, last: Bool, from: CGFloat) -> some View {
        let text = Text(piece.name).fixedSize().foregroundStyle(last ? .primary : .secondary)
        if piece.step.opens, piece.at + piece.width > from + 8 {
            // The mark under the pointer is a little wider than the name, over the chevrons.
            let at = max(piece.at - 3, from > 0 ? from : -3)
            let end = piece.at + piece.width + 3
            text.offset(x: piece.at).allowsHitTesting(false).accessibilityHidden(true)
            Button { browse.goAbove(piece.step.path) } label: { Color.clear }
                .buttonStyle(StepStyle())
                .frame(width: end - at, height: 21)
                .offset(x: at)
                .help("Go to “\(piece.step.name)”")
                .accessibilityLabel(piece.step.name)
        } else {
            text.offset(x: piece.at)
        }
    }

    /// A folder's name in the text: where it begins, and how wide it is. The middle of the chevron before it, if it has one.
    struct Piece {
        let step: BrowseStep
        let name: String
        let at, width: CGFloat
        let chevron: CGFloat?
    }

    /// The drive isn't among them, as in the path that's typed: there it's the first slash. Only where there's nothing else it's called by its name.
    static func pieces(_ steps: [BrowseStep]) -> [Piece] {
        guard steps.count > 1 || steps.first?.path != "/" else {
            return steps.map { Piece(step: $0, name: $0.name, at: 0, width: wide($0.name), chevron: nil) }
        }
        var (text, found) = ("", [(step: BrowseStep, name: Range<Int>, slash: Int?)]())
        for step in steps {
            if step.path == "/" {
                text = "/"
                continue
            }
            let slash = text.isEmpty || text == "/" ? nil : text.utf16.count
            if slash != nil { text += "/" }
            let from = text.utf16.count
            text += step.name
            found.append((step, from..<text.utf16.count, slash))
        }
        // Not by the caret's places: Core Text has those in the middle of the room between two letters.
        let line = spaced(text)
        let at = { (i: Int) in line.attributedSubstring(from: NSRange(location: 0, length: i)).size().width }
        return found.map { step, name, slash in
            // The room after a name belongs to its last letter.
            let end = at(name.upperBound) - (name.upperBound < text.utf16.count ? room : 0)
            return Piece(step: step, name: step.name, at: at(name.lowerBound), width: end - at(name.lowerBound), chevron: slash.map { at($0) + slashWidth / 2 })
        }
    }

    /// Between two names, with a chevron or a slash in the middle.
    private static let between: CGFloat = 10
    private static let slashWidth = wide("/")
    /// On each side of a slash.
    private static let room = (between - slashWidth) / 2

    /// The path in the field: each slash has as much room as a chevron.
    static func spaced(_ text: String) -> NSAttributedString {
        let all = NSMutableAttributedString(string: text, attributes: [.font: font])
        space(all)
        return all
    }

    static func space(_ all: NSMutableAttributedString) {
        let text = all.string as NSString
        all.removeAttribute(.kern, range: NSRange(location: 0, length: text.length))
        // The first slash is before the names, and none of the chevrons.
        for i in 1..<max(1, text.length) where text.character(at: i) == 0x2F {
            all.addAttribute(.kern, value: room, range: NSRange(location: i, length: 1))
            all.addAttribute(.kern, value: room, range: text.rangeOfComposedCharacterSequence(at: i - 1))
        }
    }

    static func wide(_ text: String) -> CGFloat { (text as NSString).size(withAttributes: [.font: font]).width }
    private static func end(_ path: [Piece]) -> CGFloat { path.last.map { $0.at + $0.width } ?? 0 }

    /// The folders that there's no room for, the nearest first, as a menu behind an ellipsis.
    private func more(_ steps: [BrowseStep]) -> some View {
        Menu {
            ForEach(Array(steps.enumerated()), id: \.offset) { _, step in
                Button { browse.goAbove(step.path) } label: {
                    Label { Text(step.name) } icon: { Image(systemName: "folder") }
                }
                .disabled(!step.opens)
            }
        } label: {
            Image(systemName: "ellipsis").font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary)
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

    /// How many of the first folders can't be seen as a whole, for the menu behind the ellipsis. Never the last one: that's where somebody is.
    static func hidden(_ path: [Piece], into room: CGFloat) -> Int {
        let over = end(path) - room
        guard over > 0, let last = path.indices.last else { return 0 }
        return path.indices.first { path[$0].at >= over + dots } ?? last
    }
}

extension View {
    /// The pointer for text beside the names, because a click there is for typing, and the arrow on what's a button.
    @ViewBuilder fileprivate func textPointer(_ on: Bool) -> some View {
        if #available(macOS 15, *) { pointerStyle(on ? .horizontalText : .default) } else { self }
    }
}

/// A class of its own, for `CoreModel.forward` to know it by.
final class BrowseAddressText: NSTextField {
    override class var cellClass: AnyClass? {
        get { BrowseAddressCell.self }
        set {}
    }

    /// What's left to do once it has its window and its width, and before anybody sees it.
    private var opens: (() -> Void)?

    func whenItHasItsPlace(_ opens: @escaping () -> Void) {
        self.opens = opens
        needsLayout = true
    }

    override func layout() {
        super.layout()
        guard let opens, window != nil, bounds.width > 0 else { return }
        self.opens = nil
        opens()
    }
}

/// The text is typed in a view that's wider than the field, and what's outside the field isn't drawn: at the end of a long path half a letter was missing, and
/// the caret. So it's as much narrower here.
final class BrowseAddressCell: NSTextFieldCell {
    /// From the end of a long text to the end of the field.
    static let end: CGFloat = 2.5

    private func inside(_ rect: NSRect) -> NSRect { NSRect(x: rect.minX, y: rect.minY, width: max(0, rect.width - 4), height: rect.height) }

    override func edit(withFrame rect: NSRect, in view: NSView, editor: NSText, delegate: Any?, event: NSEvent?) {
        super.edit(withFrame: inside(rect), in: view, editor: editor, delegate: delegate, event: event)
    }

    override func select(withFrame rect: NSRect, in view: NSView, editor: NSText, delegate: Any?, start: Int, length: Int) {
        super.select(withFrame: inside(rect), in: view, editor: editor, delegate: delegate, start: start, length: length)
    }
}

/// The text itself. The core hears of every letter and never writes over it, but for Tab.
struct BrowseAddressField: NSViewRepresentable {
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
        field.says("Path")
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
        // It gets its window only after this. A turn of the run loop later was too late: for a moment the text was there without its selection and without the room
        // beside its slashes, so the names jumped (the owner, 2027-01-01).
        field.whenItHasItsPlace { [weak field, coordinator = context.coordinator] in
            guard let field else { return }
            field.window?.makeFirstResponder(field)
            field.currentEditor()?.selectAll(nil)
            coordinator.space(field.currentEditor())
            coordinator.watchClicks(beside: field)
            showEnd(of: field)
        }
    }

    /// A long path shows its end, where the names were.
    private func showEnd(of field: NSTextField) {
        guard let editor = field.currentEditor() as? NSTextView, let clip = editor.superview as? NSClipView else { return }
        // It has made itself as wide as the text without the room on both sides of it, and half of the last letter was missing.
        let wide = ceil(BrowseAddress.spaced(field.stringValue).size().width) + 2 * (editor.textContainer?.lineFragmentPadding ?? 0)
        guard wide > clip.bounds.width else { return }
        editor.setFrameSize(NSSize(width: wide, height: editor.frame.height))
        clip.scroll(to: NSPoint(x: wide - clip.bounds.width, y: clip.bounds.minY))
    }

    static func dismantleNSView(_ field: BrowseAddressText, coordinator: Coordinator) { coordinator.end() }

    @MainActor
    final class Coordinator: NSObject, NSTextFieldDelegate {
        private let browse: BrowseModel
        var opening: UInt64?
        private var clicks: Any?
        var watches: Bool { clicks != nil }

        init(_ browse: BrowseModel) { self.browse = browse }

        /// The list, the sidebar and the photo never take the keyboard, so a click there wouldn't end the typing: the field kept the caret and the letters,
        /// beside a row that looked selected (the owner, 2026-12-30). So any click elsewhere puts the names back, and then does what it does.
        func watchClicks(beside field: BrowseAddressText) {
            guard clicks == nil else { return }
            clicks = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self, weak field] event in
                MainActor.assumeIsolated { if let field { self?.clicked(event, field) } }
                return event
            }
        }

        func clicked(_ event: NSEvent, _ field: BrowseAddressText) {
            let isIn = { (view: NSView?) in view.map { $0.window === event.window && $0.bounds.contains($0.convert(event.locationInWindow, from: nil)) } == true }
            guard browse.address.open, !isIn(field.superview), !isIn(field), !isIn(browse.offersPlace), !Press.onlyMoves(event, browse) else { return }
            browse.closeAddress()
        }

        func end() {
            if let clicks { NSEvent.removeMonitor(clicks) }
            clicks = nil
        }

        /// Not in the middle of a word that an input method is making.
        func space(_ editor: NSText?) {
            guard let editor = editor as? NSTextView, !editor.hasMarkedText(), let text = editor.textStorage else { return }
            text.beginEditing()
            BrowseAddress.space(text)
            text.endEditing()
        }

        func controlTextDidChange(_ note: Notification) {
            guard let field = note.object as? NSTextField else { return }
            space(field.currentEditor())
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
                    space(textView)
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
        offers.background { OffersPlace(browse: browse) }
    }

    @ViewBuilder private var offers: some View {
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

/// Where the offers are, for a click to be known as one on them.
private struct OffersPlace: NSViewRepresentable {
    let browse: BrowseModel

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        browse.offersPlace = view
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {}
}
