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
    /// 1 all photos, 2 favorites, 3 an album, 4 a folder of albums, 0 none of these.
    let album: Int
}

/// The floating folder-tree card: a titled panel over a scrollable, indented row list.
struct FolderTreePanelView: View {
    let model: CoreModel
    let maxHeight: CGFloat
    /// The widest the panel may be dragged (the window minus a margin).
    let maxWidth: CGFloat

    @State private var contentHeight: CGFloat = 0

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
                    VStack(alignment: .leading, spacing: 1) {
                        ForEach(model.treeRows) { row in
                            rowView(row)
                                .id(row.id)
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
                // short window) pulls it back — keyed on the current folder's path, so an
                // unrelated expand/collapse never yanks the scroll. Nil anchor = the minimal
                // scroll to reveal it, so an already-visible current row doesn't jump.
                .onChange(of: model.currentTreePath, initial: true) { _, _ in
                    guard let current = model.treeRows.first(where: { $0.isCurrent }) else {
                        return
                    }
                    withAnimation(.easeInOut(duration: 0.2)) {
                        proxy.scrollTo(current.id)
                    }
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
        if row.album == 5 { heading(row) } else { placeRow(row) }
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
            // Icon + name — a name click opens the folder (loads its photos).
            Button(action: { model.activateTreeRow(row.id) }) {
                HStack(spacing: 6) {
                    // Solid (not `.secondary`) so folder glyphs stay legible over the
                    // translucent panel material when bright photo content is behind it.
                    Image(systemName: icon(row))
                        .foregroundStyle(row.isCurrent ? Color.accentColor : Color.panelSecondary)
                        .frame(width: 16)
                    if row.count >= 0 && model.treeWidth < Self.roomy {
                        // The name matters more than the number: whole beside it, then at a
                        // readable length, then alone.
                        ViewThatFits(in: .horizontal) {
                            nameAndCount(row, name: name(row).fixedSize())
                            nameAndCount(
                                row,
                                name: name(row).frame(
                                    idealWidth: 72, maxWidth: .infinity, alignment: .leading))
                            name(row).frame(maxWidth: .infinity, alignment: .leading)
                        }
                    } else {
                        nameAndCount(row, name: name(row))
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(!row.hasTarget)
        }
        .padding(.leading, CGFloat(row.depth) * 14 + 10)
        .padding(.trailing, 12)
        .padding(.vertical, 3)
        .background(row.isCurrent ? Color.accentColor.opacity(0.14) : Color.clear)
    }

    /// From this width on a name and its number have room side by side.
    private static let roomy: CGFloat = 240

    private func name(_ row: FolderTreeRow) -> some View {
        Text(row.name)
            .lineLimit(1)
            .truncationMode(.middle)
            .fontWeight(row.isCurrent ? .semibold : .regular)
    }

    private func nameAndCount(_ row: FolderTreeRow, name: some View) -> some View {
        HStack(spacing: 6) {
            name
            Spacer(minLength: 6)
            if row.count >= 0 {
                Text("\(row.count)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .fixedSize()
                    .padding(.horizontal, 6)
                    .padding(.vertical, 1)
                    .background(.quaternary, in: Capsule())
            }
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
