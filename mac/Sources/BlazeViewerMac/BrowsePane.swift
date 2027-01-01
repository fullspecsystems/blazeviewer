// Browse beside the picture (task #260): the bar, the tree, the list, and a line at the bottom. It isn't a panel over
// the photo. The photo gets the room that's left, so nothing of it is ever covered.

import AppKit
import SwiftUI

struct BrowsePane: View {
    let model: CoreModel
    let browse: BrowseModel
    /// All the room it may take, with some left for the photo.
    let room: CGFloat
    /// Where the gap after Browse's button in the toolbar is. The edge looks best there: anywhere to the right of it, it runs through a button.
    let gap: CGFloat?

    /// How high the buttons of the bar are.
    static let bar: CGFloat = 28
    /// Under this the tree would leave no list.
    static let leastList: CGFloat = 190
    static let leastTree: CGFloat = 140
    /// The narrowest a list gets by itself, without anybody dragging: names and sizes still fit.
    private static let leastUsual: CGFloat = 230

    /// How wide the sidebar and the list are. `tree` nil: no sidebar, because there's nothing for it or no room in the window, or
    /// because somebody has put it away: with View > Hide Sidebar, or by dragging the pane's edge to where the two don't fit any more, which leaves
    /// less than `leastList` in `listWidth`. Put away, it leaves its room to the list, as in Finder: the pane is as wide as both were, in a window of any width.
    /// `extra` is that room, which isn't the list's own width.
    ///
    /// `endsBy`: the pane ends there at the latest, unless somebody has dragged its edge further. In a window of less than about 1,180 points the usual width would end in
    /// the middle of the toolbar's arrows (the owner, 2026-12-31).
    static func widths(
        room: CGFloat, treeWidth: CGFloat, listWidth: CGFloat, something: Bool, sidebar: Bool, endsBy: CGFloat? = nil
    ) -> (tree: CGFloat?, list: CGFloat, extra: CGFloat) {
        /// The list's width beside something that's `side` wide.
        func own(_ side: CGFloat) -> CGFloat { endsBy.map { min(listWidth, max($0 - side, leastUsual)) } ?? listWidth }
        if something, !sidebar || listWidth < leastList {
            let extra = max(treeWidth, leastTree) + 1
            return (nil, min(max(own(extra) + extra, leastList), room), extra)
        }
        guard something, sidebarFits(room) else { return (nil, min(max(own(0), leastList), room), 0) }
        let tree = min(max(treeWidth, leastTree), room - leastList)
        return (tree, min(max(own(tree + 1), leastList), room - tree), 0)
    }

    /// Whether a window with so much room for Browse has any for the sidebar.
    static func sidebarFits(_ room: CGFloat) -> Bool { room >= leastTree + leastList }

    private var widths: (tree: CGFloat?, list: CGFloat, extra: CGFloat) {
        Self.widths(
            room: room, treeWidth: browse.treeWidth, listWidth: browse.listWidth,
            something: browse.state.tree != 0 || browse.places != nil, sidebar: browse.sidebar,
            endsBy: browse.listIsPast ? nil : gap)
    }

    /// How wide the list gets when its edge is dragged. In the toolbar's gap it catches, unless the drag began there: that one follows the pointer from
    /// the first point on (Fabio, 2026-12-31: it did nothing for 8 points and then jumped).
    static func dragged(_ list: CGFloat, from: CGFloat, tree: CGFloat, gap: CGFloat?) -> CGFloat {
        guard let gap, abs(tree + list - gap) <= 8, abs(tree + from - gap) > 8, gap - tree >= leastList else { return list }
        return gap - tree
    }

    /// The list's own width once the pane's edge has been dragged to `whole`. Where there's no room for the sidebar and the narrowest list, that's less than such a list has, and the
    /// sidebar goes, as it does in a window that gets narrower. It's back as soon as there's room, in any drag, unless it's hidden (`sidebar` false). The edge doesn't stick there
    /// first, as Finder's does: it stays with the pointer (the owner, 2026-12-31).
    static func pulled(to whole: CGFloat, room: CGFloat, treeWidth: CGFloat, sidebar: Bool) -> CGFloat {
        let wanted = max(treeWidth, leastTree)
        let beside = min(wanted, room - leastList) + 1 // a narrow window squeezes it
        guard sidebar, sidebarFits(room), whole >= leastList + beside else { return whole - wanted - 1 }
        return max(whole - beside, leastList)
    }

    private func pull(to whole: CGFloat) {
        let widths = widths
        // Where the window has no room for the sidebar, all there is to drag is the list.
        let list = widths.tree == nil && widths.extra == 0 ? whole : Self.pulled(to: whole, room: room, treeWidth: browse.treeWidth, sidebar: browse.sidebar)
        browse.chooseList(list, past: gap.map { whole > $0 + 0.5 } ?? false)
    }

    private var hasTree: Bool { widths.tree != nil }
    /// The sidebar's room, with the line beside it.
    private var side: CGFloat { widths.tree.map { $0 + 1 } ?? 0 }
    private var tree: CGFloat { widths.tree ?? 0 }
    private var list: CGFloat { widths.list }

    var body: some View {
        let state = browse.state
        VStack(spacing: 0) {
            bar(state)
            Divider()
            HStack(spacing: 0) {
                if hasTree {
                    VStack(spacing: 0) {
                        if BrowsePinnedRows.count(viewing: browse.viewing, checked: browse.checkedFiles) > 0 {
                            BrowsePinnedRows(viewing: browse.viewing, checked: browse.checkedFiles, model: browse)
                            Divider()
                        }
                        BrowseSidebar(model: browse)
                    }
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
                    if let checked = browse.checkedActions { BrowseCheckedBar(browse: browse, checked: checked, width: list) }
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
                // What's dragged is the whole pane, as the sidebar can go and come back meanwhile. The list's own width is what's kept.
                width: Binding(get: { side + list }, set: { pull(to: $0) }),
                minWidth: Self.leastList, maxWidth: room + 1, sign: 1,
                catches: { side + Self.dragged($1 - side, from: $0 - side, tree: side, gap: model.toolbarIsSeen ? gap : nil) })
        }
        .onChange(of: Self.sidebarFits(room), initial: true) { browse.sidebarFits = $1 }
        .arrowCursorOnHover()
    }

    // MARK: - The bar

    private func bar(_ state: BrowseState) -> some View {
        BrowseBar(browse: browse, state: state, viewing: browse.viewing, viewedTip: browse.viewedTip, width: list + (hasTree ? tree + 1 : 0))
            .zIndex(2) // the offers of the address bar lie over the list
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
            VStack(spacing: 0) {
                words(state.empty)
                if state.offersAllFiles {
                    Button("Show All Files") { browse.setAllFiles(true) }
                        .help("List the files that Blaze can’t show as well")
                }
            }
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
            // Beside the slider, as both are about how the list looks. In the line of the filter there was no room for it (the owner, 2026-12-31).
            HStack(spacing: 0) {
                look("square.grid.2x2", "Grid", "As pictures (⌘1)", state.grid) { browse.setGrid(true) }
                look("list.bullet", "List", "As a list (⌘2)", !state.grid) { browse.setGrid(false) }
            }
            Text(state.typed.isEmpty ? Self.count(state, browse.viewing, listsChecked: browse.checkedFiles.here) : state.typed)
                .monospacedDigit()
                .foregroundStyle(state.typed.isEmpty ? .secondary : .primary)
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
        .padding(.horizontal, 8)
        .frame(height: 28)
    }

    /// As Finder marks its views: grey behind the one it is, not blue.
    private func look(
        _ icon: String, _ name: String, _ help: String, _ on: Bool, _ action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.system(size: 12))
                .frame(width: 26, height: 20)
                .background { if on { RoundedRectangle(cornerRadius: 5).fill(.quaternary) } }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(help)
        .accessibilityLabel(name)
        .accessibilityAddTraits(on ? .isSelected : [])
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

/// Browse's bar. Its first line leads somewhere: Back and Forward, Up, and the address (task #380). The second one is about what's listed: the filter, the
/// types, and two buttons with words, the one that leads to where the viewer is and the one that loads into it.
///
/// Those two have their words wherever they fit (the owner, 2026-12-29, who took a reticle without words for the button that resets the zoom): beside the filter,
/// or in a line of their own when there's no room for that. Only where the two can't stand side by side is Go to Viewed the eye alone. It's the eye that marks
/// the photo in the list and its folder in the sidebar.
///
/// How many lines it is goes by the pane's width alone. The room is reckoned as if the viewer's button were there and with the other button's words at their
/// usual length, because a click on a row changes both: the photo goes into the viewer, and View says how many are selected. Nothing may move under that click, or
/// its second half opens another row.
struct BrowseBar: View {
    let browse: BrowseModel
    let state: BrowseState
    let viewing: BrowseViewing?
    /// The tooltip of Go to Viewed. "": Browse is there, and there's no button.
    let viewedTip: String
    let width: CGFloat

    /// "Go to Viewed" beside its eye. The other button says "View 12 Folders" or something shorter for nearly everybody. Neither is ever cut. In a pane too narrow for both, the eye stays by itself, with the name in its tooltip (the owner, 2026-12-30).
    static let toViewed: CGFloat = 82
    static let usualWords: CGFloat = 97
    /// What each has around its words: its edges and its picture.
    static let edge: CGFloat = 10
    static let around: CGFloat = edge + 20 + 5 + edge
    /// From this width on the two are in the line of the filter, which keeps enough room for a word. Beside it are the types.
    static let inLine: CGFloat = 16 + 80 + 8 + 40 + 8 + around + toViewed + 6 + around + usualWords
    /// From this one on they're at least side by side.
    static let sideBySide: CGFloat = 16 + around + toViewed + 6 + around + usualWords

    /// Among the files that are viewed together (task #361) Back says where it leads, and what can't be done there isn't
    /// offered: there's no folder above them, and they're in the viewer already.
    private var among: BrowseViewing? { viewing.flatMap { $0.here ? $0 : nil } }
    private var views: Bool { among == nil || state.canView }

    var body: some View {
        VStack(spacing: 6) {
            HStack(spacing: 6) {
                steps
                BrowseAddress(browse: browse, title: BrowsePane.title(state))
            }
            .zIndex(1)
            if width < Self.inLine {
                let tight = width < Self.sideBySide
                HStack(spacing: 4) {
                    if !viewedTip.isEmpty { toViewed(eyeAlone: tight) }
                    Spacer(minLength: 0)
                    if views { loads(tight: tight) }
                }
                .frame(height: BrowsePane.bar)
            }
            HStack(spacing: 8) {
                // The one field in every width, or it would lose what's typed and the keys while somebody makes the pane wider.
                BrowseFilterField(browse: browse, asked: browse.filterAsked).frame(minWidth: 50)
                BrowseTypes(browse: browse)
                if width >= Self.inLine {
                    HStack(spacing: 6) {
                        if !viewedTip.isEmpty { toViewed(eyeAlone: false) }
                        if views { loads(tight: false) }
                    }
                }
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 8)
    }

    @ViewBuilder private var steps: some View {
        HStack(spacing: 0) {
            if let among, !among.from.isEmpty, state.canGoBack {
                back(to: among)
            } else {
                step("chevron.backward", "Back", "⌘[", state.canGoBack) { browse.back() }
            }
            Divider().frame(height: 15)
            step("chevron.forward", "Forward", "⌘]", state.canGoForward) { browse.forward() }
        }
        .browseGlass(Capsule())
        if among == nil || state.canGoUp {
            step("arrow.up", "Enclosing Folder", "⌘↑", state.canGoUp) { browse.up() }
                .browseGlass(Circle())
        }
    }

    /// Where the viewer is, when Browse is somewhere else: the eye that marks the photo in the list, and the folder's
    /// name. A click lists that folder. `width`: of the name, or as much as there is.
    func toViewed(eyeAlone: Bool) -> some View {
        Button { browse.showCurrent() } label: {
            HStack(spacing: 5) {
                Image(systemName: "eye")
                if !eyeAlone { Text(browse.goToViewed).lineLimit(1).fixedSize() }
            }
            .padding(.horizontal, eyeAlone ? 0 : Self.edge)
            .frame(width: eyeAlone ? BrowsePane.bar : nil)
            .frame(height: BrowsePane.bar)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .browseGlass(Capsule())
        .help(viewedTip)
        .accessibilityLabel(browse.goToViewed)
    }

    /// What's selected, or the folder that's listed when nothing is. The core says which, in the button's words. It's as wide for one folder as for another: which one
    /// it is, is in the blue row and in the tooltip (the owner, 2026-12-30: a name "almost never fits").
    func loads(tight: Bool) -> some View {
        Button { browse.viewPicked() } label: {
            HStack(spacing: 5) {
                Image(systemName: "photo")
                Text(state.opens).lineLimit(1).minimumScaleFactor(tight ? 0.8 : 1).fixedSize(horizontal: !tight, vertical: false)
            }
            // The same for "View Folder" as for "View 12 Folders". Its words change with every row somebody selects and with every letter of the filter, and the button
            // beside it moved to where this one had been (Fabio, 2026-12-30: "I clicked that by mistake").
            .frame(minWidth: tight ? 0 : Self.usualWords + 25)
            .padding(.horizontal, tight ? 8 : Self.edge)
            .frame(height: BrowsePane.bar)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .foregroundStyle(state.canView ? .primary : .tertiary)
        .browseGlass(Capsule())
        .disabled(!state.canView)
        .help(browse.opensTip)
        .accessibilityLabel(state.opens)
    }

    /// Back with the name of the folder it leads to, as a navigation bar has it.
    private func back(to viewing: BrowseViewing) -> some View {
        Button { browse.back() } label: {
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
        if #available(macOS 26, *), BrowseGlass.isDrawn {
            glassEffect(.regular.interactive(), in: shape)
        } else {
            background(.quaternary.opacity(0.6), in: shape)
        }
    }
}

/// Glass is only drawn on a screen. A test that looks at a picture has the buttons as they are before macOS 26.
@MainActor enum BrowseGlass { static var isDrawn = true }

/// Which types of files are listed. The core knows the types and how many there are of each, so a new one is in this menu
/// without anything done to it. Only what the folder has is offered.
private struct BrowseTypes: View {
    let browse: BrowseModel

    var body: some View {
        let types = browse.types
        let on = types.filter(\.on)
        Menu {
            if let all = browse.state.allFiles {
                Toggle("Viewable Files", isOn: Binding(get: { !all }, set: { _ in browse.setAllFiles(false) }))
                Toggle("All Files", isOn: Binding(get: { all }, set: { _ in browse.setAllFiles(true) }))
                Divider()
            }
            Toggle("All Types", isOn: Binding(get: { on.isEmpty }, set: { _ in browse.setTypes([]) }))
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
        .help(on.isEmpty ? "Choose which files are listed" : "Only \(on.map(\.name).joined(separator: ", ")) are listed")
        .accessibilityLabel("Types of files")
        .accessibilityValue(on.isEmpty ? "All Types" : on.map(\.name).joined(separator: ", "))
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
        field.says("Filter by name")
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
