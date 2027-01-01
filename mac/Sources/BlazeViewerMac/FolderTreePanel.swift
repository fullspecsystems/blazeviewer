// The native folder tree (⇧F, task #54) — a Finder-style browser for disk decks (chevron
// expand/collapse + name-to-open, decoupled so you can walk photo-less folders to find
// one), falling back to the v1 flat list for archive/empty decks (click-to-activate). The
// core owns the resident tree model (FsTree) + navigation; this view renders its flattened
// rows on the leading edge. `treeUsesFs` picks the interaction: chevrons + separate
// open/toggle (Finder) vs a single activate per row (v1).

import SwiftUI

/// One folder-tree row. `depth` sets the indent; `isCurrent` = "you are here"; `isUp` =
/// the v1 up affordance; `hasChildren` = worth a chevron (Finder); `expanded`/`loading` =
/// chevron state; `count` = photo badge (-1 none); `hasTarget` = openable.
struct FolderTreeRow: Identifiable {
    let id: Int
    let depth: Int
    let name: String
    let isCurrent: Bool
    let isUp: Bool
    let hasChildren: Bool
    let expanded: Bool
    let loading: Bool
    let count: Int
    let hasTarget: Bool
    /// An archive leaf row (task #108): draw a zipper icon; a click opens the archive.
    let isArchive: Bool
    /// 1 all photos, 2 favorites, 3 an album, 4 a folder of albums, 5 a heading, 6 the one with a + for
    /// a new album, from 10 on media types, 0 none of these.
    let album: Int
    /// The id of an album that can be changed, or empty.
    let ownAlbum: String
    /// The path of a folder on disk, or empty.
    let folder: String
}

/// A number key that the panel's menu can give to a place.
struct PlaceKey: Identifiable {
    let slot: Int
    let title: String
    let on: Bool
    var id: Int { slot }
}

/// Brings the folder of the photo on screen into view, once each time it's another one. Its row can come later than
/// its path, because the folders above it are read from the disk first (task #311). A row that only moves, when
/// something above it is opened or closed, leaves the list where it is.
struct FolderToReveal {
    struct Place: Equatable {
        let path: String
        let row: Int?
    }

    private var path: String?
    private var waiting = false

    /// The row to scroll to now.
    mutating func row(for place: Place) -> Int? {
        if place.path != path {
            path = place.path
            waiting = true
        }
        guard waiting, let row = place.row else { return nil }
        waiting = false
        return row
    }
}

/// The floating folder-tree card: a titled panel over a scrollable, indented row list.
struct FolderTreePanelView: View {
    let model: CoreModel
    let maxHeight: CGFloat
    /// The widest the panel may be dragged (the window minus a margin).
    let maxWidth: CGFloat

    @State private var contentHeight: CGFloat = 0
    @State private var toReveal = FolderToReveal()

    private let chromeHeight = PanelMetrics.headerHeight + 2  // header + groove

    private var scrollHeight: CGFloat {
        let available = max(120, maxHeight - chromeHeight)
        let content = contentHeight > 0 ? contentHeight : available
        return min(content, available)
    }

    var body: some View {
        VStack(spacing: 0) {
            // The left pane's shared tab bar (task #83): Folders | Thumbnails.
            LeftPaneTabBar(
                model: model, selected: 0, width: min(model.treeWidth, maxWidth),
                closeHelp: "Close (⇧F)"
            ) { model.closeTree() }
            PanelDivider()

            ScrollViewReader { proxy in
                ScrollView {
                    // Only the rows in sight are made. With all of them, 60,000 folders froze the app and then
                    // brought it down (task #311).
                    LazyVStack(alignment: .leading, spacing: 1) {
                        ForEach(0..<model.treeRowCount, id: \.self) { i in
                            rowView(model.treeRow(i))
                        }
                    }
                    .padding(.vertical, 6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(
                        GeometryReader { g in
                            Color.clear.preference(
                                key: TreeContentHeight.self, value: g.size.height)
                        }
                    )
                }
                .frame(height: scrollHeight)
                .onPreferenceChange(TreeContentHeight.self) { contentHeight = $0 }
                // Advancing to a folder that scrolled out of view (⌘←/→ especially, on a
                // short window) pulls it back. Nil anchor = the minimal scroll to reveal it,
                // so an already-visible current row doesn't jump.
                .onChange(of: FolderToReveal.Place(path: model.currentTreePath, row: model.treeCurrentRow), initial: true)
                { _, place in
                    guard let row = toReveal.row(for: place) else { return }
                    withAnimation(.easeInOut(duration: 0.2)) {
                        proxy.scrollTo(row)
                    }
                }
                .onChange(of: model.treeReveals) { _, _ in
                    withAnimation(.easeInOut(duration: 0.2)) { proxy.scrollTo(model.treeReveal) }
                }
            }
        }
        .frame(width: min(model.treeWidth, maxWidth))
        .panelBackground(opacity: model.panelOpacity)
        // Drag the trailing edge to resize (120pt floor — tabs go icon-only there).
        .overlay(alignment: .trailing) {
            ResizeHandle(
                model: model,
                width: Binding(get: { model.treeWidth }, set: { model.treeWidth = $0 }),
                minWidth: 120, maxWidth: maxWidth, sign: 1)
        }
        .arrowCursorOnHover()
    }

    @ViewBuilder
    private func rowView(_ row: FolderTreeRow) -> some View {
        if row.album == 5 {
            heading(row)
        } else if row.album == 6 {
            // On top of the heading, so a click anywhere else folds it up.
            heading(row).overlay(alignment: .bottomTrailing) {
                PanelIconButton(
                    icon: "plus", width: 22, help: "New Album", label: "New Album"
                ) { model.askForAlbumName() }
                .padding(.trailing, 12)
                .padding(.bottom, 3)
            }
        } else if !row.ownAlbum.isEmpty || !row.folder.isEmpty {
            // Anywhere on the row, and in the thin gap to the next one.
            placeRow(row).contentShape(Rectangle().inset(by: -0.5))
                .contextMenu { PlaceMenu(model: model, row: row) }
        } else {
            placeRow(row)
        }
    }

    /// Albums and Media Types in a photo library, as in Photos: a click anywhere folds it up.
    private func heading(_ row: FolderTreeRow) -> some View {
        Button(action: { model.toggleTreeRow(row.id) }) {
            HStack(spacing: 4) {
                Image(systemName: "chevron.right")
                    .font(.caption2)
                    .rotationEffect(.degrees(row.expanded ? 90 : 0))
                    .frame(width: 16, height: 16)
                Text(row.name)
                    .font(.system(size: 11, weight: .semibold))
                    .lineLimit(1)
                Spacer(minLength: 6)
            }
            .foregroundStyle(Color.panelSecondary)
            .padding(.leading, 10)
            .padding(.trailing, 12)
            .padding(.top, 10)
            .padding(.bottom, 3)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(.isHeader)
        .accessibilityValue(row.expanded ? "Expanded" : "Collapsed")
    }

    private func placeRow(_ row: FolderTreeRow) -> some View {
        HStack(spacing: 4) {
            // Disclosure chevron (Finder tree) — expand/collapse, no photo load.
            if model.treeUsesFs {
                disclosure(row)
            }
            if row.isCurrent && model.newestArrow != 0 {
                withArrow(row)
            } else {
                placeButton(row, icon: true) {
                    if row.count >= 0 && model.treeWidth < Self.roomy {
                        // The name matters more than the number: whole beside it, then at a
                        // readable length, then alone.
                        ViewThatFits(in: .horizontal) {
                            nameAndCount(row, name: name(row).fixedSize())
                            nameAndCount(row, name: readable(row))
                            name(row).frame(maxWidth: .infinity, alignment: .leading)
                        }
                    } else {
                        nameAndCount(row, name: name(row))
                    }
                }
            }
        }
        .padding(.leading, CGFloat(row.depth) * 14 + 10)
        .padding(.trailing, 12)
        .padding(.vertical, 3)
        .background(row.isCurrent ? Color.accentColor.opacity(0.14) : Color.clear)
    }

    /// A click on the icon or the name opens the place.
    private func placeButton(
        _ row: FolderTreeRow, icon shown: Bool, @ViewBuilder label: () -> some View
    ) -> some View {
        Button(action: { model.activateTreeRow(row.id) }) {
            HStack(spacing: 6) {
                if shown {
                    // Solid (not `.secondary`) so folder glyphs stay legible over the
                    // translucent panel material when bright photo content is behind it.
                    Image(systemName: icon(row))
                        .foregroundStyle(row.isCurrent ? Color.accentColor : Color.panelSecondary)
                        .frame(width: 16)
                }
                label()
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!row.hasTarget)
        .accessibilityAddTraits(row.isCurrent ? .isSelected : [])
    }

    /// The open album, away from its newest photo. The arrow is a button of its own, so the number
    /// beside it is one more, that does what the name does.
    @ViewBuilder
    private func withArrow(_ row: FolderTreeRow) -> some View {
        let down = model.newestArrow == 2
        let go = { model.panelAction("go_to_first") }
        let help = model.withShortcut("Go to Newest Photo", "go_to_first")
        if model.treeWidth < Self.narrow {
            // No room for one more. The name says which album this is, and the icon doesn't.
            HStack(spacing: 6) {
                newest(down, width: 16, help, go)
                placeButton(row, icon: false) {
                    name(row).frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        } else {
            let arrow = newest(down, width: 22, help, go)
            let count = Button(action: { model.activateTreeRow(row.id) }) { badge(row) }
                .buttonStyle(.plain)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) {
                    placeButton(row, icon: true) { named(name(row).fixedSize()) }
                    arrow
                    count
                }
                HStack(spacing: 6) {
                    placeButton(row, icon: true) { named(readable(row)) }
                    arrow
                    count
                }
                HStack(spacing: 6) {
                    placeButton(row, icon: true) { named(name(row)) }
                    arrow
                }
            }
        }
    }

    /// Back to the newest photo (the owner's wish, 2026-12-23).
    private func newest(
        _ down: Bool, width: CGFloat, _ help: String, _ go: @escaping () -> Void
    ) -> some View {
        PanelIconButton(
            icon: down ? "arrow.down.to.line" : "arrow.up.to.line", width: width, help: help,
            label: "Go to Newest Photo", action: go)
    }

    private func named(_ name: some View) -> some View {
        HStack(spacing: 0) {
            name
            Spacer(minLength: 0)
        }
    }

    /// Under this width the arrow takes the icon's place.
    private static let narrow: CGFloat = 160

    /// From this width on a name and its number have room side by side.
    private static let roomy: CGFloat = 240

    private func name(_ row: FolderTreeRow) -> some View {
        Text(row.name)
            .lineLimit(1)
            .truncationMode(.middle)
            .fontWeight(row.isCurrent ? .semibold : .regular)
    }

    /// Cut short, but not beyond recognition.
    private func readable(_ row: FolderTreeRow) -> some View {
        name(row).frame(idealWidth: 72, maxWidth: .infinity, alignment: .leading)
    }

    private func nameAndCount(_ row: FolderTreeRow, name: some View) -> some View {
        HStack(spacing: 6) {
            name
            Spacer(minLength: 6)
            badge(row)
        }
    }

    @ViewBuilder
    private func badge(_ row: FolderTreeRow) -> some View {
        if row.count >= 0 {
            Text(row.count.formatted())
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .fixedSize()
                .padding(.horizontal, 6)
                .padding(.vertical, 1)
                .background(.quaternary, in: Capsule())
        }
    }

    @ViewBuilder
    private func disclosure(_ row: FolderTreeRow) -> some View {
        if row.loading {
            ProgressView()
                .controlSize(.small)
                .scaleEffect(0.7)
                .frame(width: 16)
        } else if row.hasChildren {
            Button(action: { model.toggleTreeRow(row.id) }) {
                Image(systemName: "chevron.right")
                    .font(.caption2)
                    .foregroundStyle(Color.panelSecondary)
                    .rotationEffect(.degrees(row.expanded ? 90 : 0))
                    .frame(width: 16, height: 16)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        } else {
            Color.clear.frame(width: 16)
        }
    }

    /// A photo library's media types, in the core's order (`MediaKind::ALL`).
    static let mediaIcons = [
        "video", "person.crop.square", "livephoto", "f.cursive", "view.3d", "plusminus.circle", "pano",
        "timelapse", "slowmo", "film", "square.stack.3d.down.right", "camera.viewfinder", "record.circle",
        "square.stack.3d.forward.dottedline", "r.square.on.square",
    ]

    private func icon(_ row: FolderTreeRow) -> String {
        if row.isUp { return "arrow.up.left" }
        switch row.album {
        case 1: return "photo.on.rectangle"
        case 2: return "heart"
        case 3: return "rectangle.stack"
        // Filled, because an outline looks too much like an album's.
        case 4: return "folder.fill"
        case 10...: return Self.mediaIcons[min(row.album - 10, Self.mediaIcons.count - 1)]
        default: break
        }
        if row.isArchive { return "doc.zipper" }  // task #108: archives as zipper leaves
        if row.isCurrent { return "folder.fill" }
        return "folder"
    }
}

/// Measures the row list's natural height for fit-to-content-then-scroll.
private struct TreeContentHeight: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// What a right-click on a folder or an album offers (task #286, the owner's list). A view of its own, so
/// nothing is looked up before the menu opens.
private struct PlaceMenu: View {
    let model: CoreModel
    let row: FolderTreeRow

    var body: some View {
        if row.ownAlbum.isEmpty {
            Button("Show in Finder") {
                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: row.folder)])
            }
            Button("Copy Path") { model.copyFolderPath(row.folder) }
            Divider()
            keys
        } else {
            Button("Rename…") { model.askForAlbumName(row.ownAlbum) }
            keys
            Divider()
            Button("New Album…") { model.askForAlbumName() }
        }
    }

    /// The one it has is checked. Choosing that again takes it away.
    private var keys: some View {
        Menu("Quick Sort Key") {
            ForEach(model.keysToGive(row)) { key in
                Toggle(
                    key.title,
                    isOn: Binding(
                        get: { key.on }, set: { model.giveKey($0 ? key.slot : nil, to: row) }))
            }
        }
    }
}

/// A small button at the end of a row. It's no taller than the text beside it, so the rows stay where
/// they are when it comes and goes.
private struct PanelIconButton: View {
    let icon: String
    let width: CGFloat
    let help: String
    let label: String
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(hovered ? Color.white : Color.accentColor)
                .frame(width: width, height: 16)
                .background(
                    hovered ? Color.accentColor : .clear, in: RoundedRectangle(cornerRadius: 5)
                )
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .help(help)
        .accessibilityLabel(label)
    }
}
