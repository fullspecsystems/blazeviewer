// Browse beside the picture (task #260): the bar, the tree, the list, and a line at the bottom. It isn't a panel over
// the photo. The photo gets the room that's left, so nothing of it is ever covered.

import AppKit
import SwiftUI

struct BrowsePane: View {
    let model: CoreModel
    let browse: BrowseModel
    /// All the room it may take, with some left for the photo.
    let room: CGFloat

    /// How high the buttons of the bar are.
    static let bar: CGFloat = 28
    /// Under this the tree would leave no list.
    static let leastList: CGFloat = 190
    private static let leastTree: CGFloat = 140

    /// How wide the sidebar and the list are. `tree` nil: no sidebar, because there's nothing for it or no room, or
    /// because somebody has hidden it (View > Hide Sidebar). Hidden, it leaves its room to the list, as in Finder: the
    /// pane stays as wide as it was. `extra` is that room, which isn't the list's own width.
    static func widths(room: CGFloat, treeWidth: CGFloat, listWidth: CGFloat, something: Bool, sidebar: Bool)
        -> (tree: CGFloat?, list: CGFloat, extra: CGFloat)
    {
        let fits = something && room >= leastTree + leastList
        let tree = min(max(treeWidth, leastTree), room - leastList)
        let shown = fits && sidebar
        let extra = fits && !sidebar ? tree + 1 : 0
        let list = min(max(listWidth + extra, leastList), room - (shown ? tree : 0))
        return (shown ? tree : nil, list, extra)
    }

    private var widths: (tree: CGFloat?, list: CGFloat, extra: CGFloat) {
        Self.widths(
            room: room, treeWidth: browse.treeWidth, listWidth: browse.listWidth,
            something: browse.state.tree != 0 || browse.places != nil, sidebar: browse.sidebar)
    }
    private var hasTree: Bool { widths.tree != nil }
    private var tree: CGFloat { widths.tree ?? 0 }
    private var list: CGFloat { widths.list }

    var body: some View {
        let state = browse.state
        VStack(spacing: 0) {
            bar(state)
            Divider()
            HStack(spacing: 0) {
                if hasTree {
                    BrowseSidebar(model: browse)
                        .frame(width: tree)
                        .overlay(alignment: .trailing) {
                            ResizeHandle(
                                model: model,
                                width: Binding(get: { tree }, set: { browse.treeWidth = $0 }),
                                minWidth: Self.leastTree, maxWidth: max(Self.leastTree, room - list), sign: 1)
                        }
                        .zIndex(1)
                    Divider()
                }
                VStack(spacing: 0) {
                    ZStack {
                        if state.grid {
                            BrowseGrid(model: browse, width: list)
                        } else {
                            BrowseList(model: browse, width: list)
                        }
                    }
                    .overlay { nothing(state) }
                    Divider()
                    foot(state)
                }
                .frame(width: list)
                .background(Color(nsColor: .controlBackgroundColor))
            }
        }
        // It gives way when the window gets smaller. With a fixed width, the window couldn't.
        .frame(width: list + (hasTree ? tree + 1 : 0))
        .frame(minWidth: Self.leastList, maxWidth: list + (hasTree ? tree + 1 : 0), alignment: .leading)
        .clipped()
        .background { Color(nsColor: .windowBackgroundColor).ignoresSafeArea() }
        // A `Divider` in an overlay lies down.
        .overlay(alignment: .trailing) { Color(nsColor: .separatorColor).frame(width: 1).ignoresSafeArea() }
        .overlay(alignment: .trailing) {
            ResizeHandle(
                model: model,
                // What's dragged is the list with the hidden sidebar's room in it. The list's own width is what's kept.
                width: Binding(get: { list }, set: { browse.listWidth = $0 - widths.extra }),
                minWidth: Self.leastList, maxWidth: max(Self.leastList, room - (hasTree ? tree : 0)), sign: 1)
        }
        .arrowCursorOnHover()
    }

    // MARK: - The bar

    private func bar(_ state: BrowseState) -> some View {
        VStack(spacing: 6) {
            BrowseHead(
                state: state, viewing: browse.viewing, viewerName: browse.viewerName,
                back: { browse.back() }, forward: { browse.forward() }, up: { browse.up() },
                view: { browse.viewPicked() }, showCurrent: { browse.showCurrent() })
            HStack(spacing: 8) {
                BrowseFilterField(browse: browse, asked: browse.filterAsked)
                BrowseTypes(browse: browse)
                HStack(spacing: 0) {
                    look("square.grid.2x2", "Grid", "As pictures", state.grid) { browse.setGrid(true) }
                    look("list.bullet", "List", "As a list", !state.grid) { browse.setGrid(false) }
                }
                .padding(2)
                .browseGlass(Capsule())
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 8)
    }

    /// As Finder marks its views: grey behind the one it is, not blue.
    private func look(
        _ icon: String, _ name: String, _ help: String, _ on: Bool, _ action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: icon)
                .frame(width: 30, height: Self.bar - 4)
                .background { if on { Capsule().fill(.quaternary) } }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(help)
        .accessibilityLabel(name)
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    static func title(_ state: BrowseState) -> String { state.title }

    // MARK: - Instead of rows, and below them

    @ViewBuilder
    private func nothing(_ state: BrowseState) -> some View {
        if state.notAllowed {
            VStack(spacing: 0) {
                words(state.trouble)
                Button("Open System Settings…") {
                    let page = "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders"
                    if let url = URL(string: page) { NSWorkspace.shared.open(url) }
                }
                .help("Allow it under Privacy & Security, Files & Folders")
            }
        } else if !state.trouble.isEmpty {
            words(state.trouble)
        } else if state.reading {
            ProgressView().controlSize(.small)
        } else if state.rows == 0, !state.pending {
            words(Self.empty(state.filter, browse.types.filter(\.on)))
        }
    }

    private func words(_ text: String) -> some View {
        Text(text)
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.center)
            .padding(24)
            .allowsHitTesting(false)
    }

    private func foot(_ state: BrowseState) -> some View {
        HStack(spacing: 8) {
            Text(Self.count(state, browse.viewing, listsChecked: browse.checkedFiles.here))
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .center)
            // Where Finder has it. A narrow pane needs the room for the words.
            if list >= 240 {
                Slider(value: Binding(get: { state.size }, set: { browse.setSize($0) }), in: browse.sizes)
                    .controlSize(.mini)
                    .labelsHidden()
                    .frame(width: 84)
                    .help("Change the size of the pictures")
                    .accessibilityLabel("Picture size")
                    .accessibilityValue("\(Int(state.size)) points")
            }
        }
        .font(.caption)
        .padding(.horizontal, 10)
        .frame(height: 24)
    }

    static func empty(_ filter: String, _ types: [BrowseType]) -> String {
        if !filter.isEmpty { return "Nothing here matches “\(filter)”" }
        guard let one = types.first else { return "No photos, videos or folders here" }
        // "3D Models" keeps its capital.
        let name = one.name.hasPrefix("3D") ? "3D models" : one.name.lowercased()
        return types.count == 1 ? "No \(name) here" : "Nothing of these types here"
    }

    /// Among the files that are viewed together the core has the words: "6 files from 2 folders".
    static func count(_ state: BrowseState, _ viewing: BrowseViewing? = nil, listsChecked: Bool = false) -> String {
        guard !state.reading, state.trouble.isEmpty else { return " " }
        let items = "\(state.of.formatted()) \(state.of == 1 ? "item" : "items")"
        var listed = state.rows == state.of ? items : "\(state.rows.formatted()) of \(items)"
        if let viewing, viewing.here, !viewing.says.isEmpty, state.rows == state.of { listed = viewing.says }
        // Selected rows and checked files are two things, each with its own number. One selected row is only where somebody is, and Finder doesn't
        // say more either. Where all files are checked, that's no news.
        var parts = [listed]
        if state.selected > 1 { parts.append("\(state.selected.formatted()) selected") }
        if state.checked > 0, !listsChecked { parts.append("\(state.checked.formatted()) checked") }
        return parts.joined(separator: ", ")
    }
}

/// The first line of Browse's bar: Back and Forward, Up, the heading, and two buttons with words, the one that leads to
/// where the viewer is and the one that loads into it.
///
/// Those two never become an icon alone, however narrow the pane is (the owner, 2026-12-29, who took a reticle without
/// words for the button that resets the zoom). When everything doesn't fit in one line, the folder's name is shortened in
/// the middle first, and after that the two buttons go into a line of their own below the heading. In the narrowest
/// pane, where the two can't stand side by side with any words left, each has a line.
///
/// How many lines it is goes by the pane's width and the heading alone. It's measured as if the viewer's button were
/// there and with the other button's words at their usual length, because a click on a row changes both: the photo goes
/// into the viewer, and View says the row's name. Nothing may move under that click, or its second half opens another row.
struct BrowseHead: View {
    let state: BrowseState
    let viewing: BrowseViewing?
    /// The folder, archive or album in the viewer. "": Browse is there, and there's no button for it.
    let viewerName: String
    var back: () -> Void = {}
    var forward: () -> Void = {}
    var up: () -> Void = {}
    var view: () -> Void = {}
    var showCurrent: () -> Void = {}

    /// How short the viewer's folder may get in its button before the buttons go below: a few letters and the dots.
    static let leastName: CGFloat = 48
    /// How wide "View Folder" is, which is what the other button says when nothing is selected.
    static let usualWords: CGFloat = 76
    /// The room the viewer's button needs at its shortest: its edges, the eye and that name.
    static let leastThere: CGFloat = 11 + 20 + 5 + leastName + 11

    /// Among the files that are viewed together (task #361) Back says where it leads, and what can't be done there isn't
    /// offered: there's no folder above them, and they're in the viewer already.
    private var among: BrowseViewing? { viewing.flatMap { $0.here ? $0 : nil } }
    private var views: Bool { among == nil || state.canView }

    var body: some View {
        ViewThatFits(in: .horizontal) {
            // One line. The name counts as short as it may get there, so it's shortened before anything moves.
            HStack(spacing: 6) {
                steps
                heading.layoutPriority(1)
                Spacer(minLength: 8)
                thereOrItsRoom
                if views { loads(measured: true) }
            }
            VStack(spacing: 6) {
                HStack(spacing: 6) {
                    steps
                    heading
                    Spacer(minLength: 0)
                }
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 6) {
                        thereOrItsRoom
                        Spacer(minLength: 0)
                        if views { loads(measured: true) }
                    }
                    // A line each. The viewer's has its room also while there's no button, as above.
                    VStack(spacing: 6) {
                        HStack(spacing: 0) {
                            Spacer(minLength: 0)
                            if views { loads(measured: false) }
                        }
                        .frame(height: BrowsePane.bar)
                        HStack(spacing: 0) {
                            if !viewerName.isEmpty { there(ideal: nil) }
                            Spacer(minLength: 0)
                        }
                        .frame(height: BrowsePane.bar)
                    }
                }
            }
        }
    }

    /// The viewer's button, or the room it would need at its shortest. The room gives way to everything else, so it
    /// only counts when the line is measured.
    @ViewBuilder private var thereOrItsRoom: some View {
        if viewerName.isEmpty {
            Color.clear
                .frame(minWidth: 0, idealWidth: Self.leastThere, maxWidth: Self.leastThere)
                .frame(height: 1)
                .layoutPriority(-1)
                .accessibilityHidden(true)
        } else {
            there(ideal: Self.leastName)
        }
    }

    @ViewBuilder private var steps: some View {
        HStack(spacing: 0) {
            if let among, !among.from.isEmpty, state.canGoBack {
                back(to: among)
            } else {
                step("chevron.backward", "Back", "⌘[", state.canGoBack, back)
            }
            Divider().frame(height: 15)
            step("chevron.forward", "Forward", "⌘]", state.canGoForward, forward)
        }
        .browseGlass(Capsule())
        if among == nil || state.canGoUp {
            step("arrow.up", "Enclosing Folder", "⌘↑", state.canGoUp, up)
                .browseGlass(Circle())
        }
    }

    private var heading: some View {
        Text(BrowsePane.title(state))
            .font(.headline)
            .lineLimit(1)
            .truncationMode(.middle)
            .padding(.leading, 4)
            .help(state.folder)
    }

    /// Where the viewer is, when Browse is somewhere else: the eye that marks the photo in the list, and the folder's
    /// name. A click lists that folder. `ideal`: how wide the name counts when the line is measured.
    private func there(ideal: CGFloat?) -> some View {
        Button(action: showCurrent) {
            HStack(spacing: 5) {
                Image(systemName: "eye")
                Text(viewerName).lineLimit(1).truncationMode(.middle).frame(idealWidth: ideal)
            }
            .padding(.horizontal, 11)
            .frame(height: BrowsePane.bar)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .browseGlass(Capsule())
        .help("Show in Browse what's in the viewer")
        .accessibilityLabel("Show \(viewerName) in Browse")
    }

    /// What's selected, or the folder that's listed when nothing is. The core says which, in the button's words.
    /// `measured`: the words count as long as "View Folder" when the line is measured, whatever they say.
    private func loads(measured: Bool) -> some View {
        Button(action: view) {
            HStack(spacing: 5) {
                Image(systemName: "photo")
                Text(state.opens).lineLimit(1).truncationMode(.middle).frame(idealWidth: measured ? Self.usualWords : nil)
            }
            .padding(.horizontal, 11)
            .frame(height: BrowsePane.bar)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .foregroundStyle(state.canView ? .primary : .tertiary)
        .browseGlass(Capsule())
        .disabled(!state.canView)
        .help(state.selected == 0 ? "Load everything in this folder into the viewer" : "Load what's selected into the viewer")
        .accessibilityLabel(state.opens)
    }

    /// Back with the name of the folder it leads to, as a navigation bar has it.
    private func back(to viewing: BrowseViewing) -> some View {
        Button(action: back) {
            HStack(spacing: 3) {
                Image(systemName: "chevron.backward").font(.system(size: 14, weight: .medium))
                Text(viewing.from).lineLimit(1).truncationMode(.middle)
            }
            .padding(.leading, 8)
            .padding(.trailing, 10)
            .frame(height: BrowsePane.bar)
            .frame(maxWidth: 150)
            .fixedSize(horizontal: true, vertical: false)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("\(BrowseSidebar.backHelp(viewing)) (⌘[)")
        .accessibilityLabel(BrowseSidebar.backHelp(viewing))
    }

    private func step(_ icon: String, _ name: String, _ key: String, _ on: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.system(size: 14, weight: .medium))
                .frame(width: BrowsePane.bar, height: BrowsePane.bar)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(on ? .primary : .tertiary)
        .disabled(!on)
        .help("\(name) (\(key))")
        .accessibilityLabel(name)
    }
}

extension View {
    /// The glass that macOS puts the buttons of its own toolbars on, so these look like Finder's. Before macOS 26 there is
    /// none, and buttons had a plain grey behind them.
    @ViewBuilder
    fileprivate func browseGlass(_ shape: some Shape) -> some View {
        if #available(macOS 26, *) {
            glassEffect(.regular.interactive(), in: shape)
        } else {
            background(.quaternary.opacity(0.6), in: shape)
        }
    }
}

/// Which types of files are listed. The core knows the types and how many there are of each, so a new one is in this menu
/// without anything done to it. Only what the folder has is offered.
private struct BrowseTypes: View {
    let browse: BrowseModel

    var body: some View {
        let types = browse.types
        let on = types.filter(\.on)
        Menu {
            Toggle("All Files", isOn: Binding(get: { on.isEmpty }, set: { _ in browse.setTypes([]) }))
            Divider()
            ForEach(types.filter { $0.count > 0 || $0.on }) { type in
                Toggle(
                    isOn: Binding(
                        get: { type.on },
                        set: { now in browse.setTypes(on.filter { $0 != type } + (now ? [type] : [])) })
                ) { Text(type.name) }
                .badge(type.count)
            }
        } label: {
            Label(Self.words(on), systemImage: "line.3.horizontal.decrease")
                .labelStyle(TypesLabel(says: !on.isEmpty))
        }
        .menuStyle(.button)
        .menuIndicator(.hidden)
        .buttonStyle(.plain)
        .fixedSize()
        .help(on.isEmpty ? "Show only some types of files" : "Only \(on.map(\.name).joined(separator: ", ")) are listed")
        .accessibilityLabel("Types of files")
        .accessibilityValue(on.isEmpty ? "All Files" : on.map(\.name).joined(separator: ", "))
    }

    /// "Videos", or "2 Types" when there'd be no room for all of them.
    static func words(_ on: [BrowseType]) -> String {
        on.count > 1 ? "\(on.count) Types" : on.first?.name ?? ""
    }
}

/// A plain sign, or while it filters, in colour and with words, so that nobody wonders where the other files are.
private struct TypesLabel: LabelStyle {
    let says: Bool

    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 4) {
            configuration.icon
            if says { configuration.title.lineLimit(1) }
        }
        .font(.callout)
        .foregroundStyle(says ? AnyShapeStyle(.white) : AnyShapeStyle(.primary))
        .padding(.horizontal, says ? 11 : 9)
        .frame(height: BrowsePane.bar)
        .background { if says { Capsule().fill(Color.accentColor) } }
        .browseGlass(Capsule())
        .contentShape(Capsule())
    }
}

/// The filter. A field of AppKit's own, because it has to say when it's left with the arrows or Return, and an input
/// method's keys must stay its own meanwhile.
private struct BrowseFilterField: NSViewRepresentable {
    let browse: BrowseModel
    let asked: Int

    func makeCoordinator() -> Coordinator { Coordinator(browse) }

    func makeNSView(context: Context) -> NSSearchField {
        let field = NSSearchField()
        field.placeholderString = "Filter"
        field.setAccessibilityLabel("Filter by name")
        field.delegate = context.coordinator
        field.focusRingType = .default
        field.sendsSearchStringImmediately = true
        return field
    }

    func updateNSView(_ field: NSSearchField, context: Context) {
        // Another folder begins without one. What's being typed is never written over.
        let typing = field.currentEditor() != nil
        if field.stringValue != browse.state.filter, !typing || browse.state.filter.isEmpty && !context.coordinator.fresh {
            field.stringValue = browse.state.filter
        }
        context.coordinator.fresh = false
        guard browse.filterAnswered != asked else { return }
        browse.filterAnswered = asked
        // When ⌘F opened Browse, the field gets its window only after this.
        DispatchQueue.main.async { field.window?.makeFirstResponder(field) }
    }

    @MainActor
    final class Coordinator: NSObject, NSSearchFieldDelegate {
        private let browse: BrowseModel
        /// Something has been typed that the core hasn't said back yet.
        var fresh = false

        init(_ browse: BrowseModel) { self.browse = browse }

        func controlTextDidChange(_ note: Notification) {
            guard let field = note.object as? NSSearchField else { return }
            fresh = true
            browse.setFilter(field.stringValue)
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
            switch command {
            case #selector(NSResponder.moveDown(_:)), #selector(NSResponder.insertTab(_:)):
                leave(control)
                browse.enterList()
            case #selector(NSResponder.insertNewline(_:)):
                leave(control)
                browse.openFound()
            case #selector(NSResponder.cancelOperation(_:)):
                // One press without a filter quits, as Esc does by the photo and in the list (the owner, 2026-12-29: three
                // presses were two too many). With something typed it clears that first and the list has the keys. The
                // core does either, by what the filter is.
                leave(control)
                if !control.stringValue.isEmpty {
                    control.stringValue = ""
                    fresh = true
                }
                browse.escape()
            default: return false
            }
            return true
        }

        /// The field has the keyboard no more, and nobody else needs it: keys go through the app's monitor.
        private func leave(_ control: NSControl) { control.window?.makeFirstResponder(nil) }
    }
}
