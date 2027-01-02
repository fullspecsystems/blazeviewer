// A book's contents in the left pane, beside Folders and Thumbnails (task #461). P opens them, and P again brings back what was there. The egui hosts have the same in
// `panels_ui/contents.rs`.

import SwiftUI

/// What the core says of them (`BookContents`).
struct BookContents: Decodable, Equatable {
    struct Row: Decodable, Equatable, Identifiable {
        let line: Int
        let level: Int
        let title: String
        let leads: Bool
        /// There are lines below it, and whether they show.
        let open: Bool?
        let here: Bool
        var id: Int { line }
    }

    let title, author: String
    let folds: Bool
    let rows: [Row]
}

struct BookContentsPanelView: View {
    let model: CoreModel
    let contents: BookContents
    let maxHeight: CGFloat
    let maxWidth: CGFloat

    @State private var listHeight: CGFloat = 0
    private var width: CGFloat { min(model.treeWidth, maxWidth) }
    private var here: Int? { contents.rows.first(where: \.here)?.line }

    var body: some View {
        VStack(spacing: 0) {
            LeftPaneTabBar(model: model, selected: 2, width: width, closeHelp: model.withShortcut("Close", "play_pause")) { model.toggleBookContents() }
            PanelDivider()
            if !contents.title.isEmpty {
                VStack(alignment: .leading, spacing: 1) {
                    Text(contents.title).font(.callout.weight(.semibold)).lineLimit(2)
                    if !contents.author.isEmpty { Text(contents.author).font(.callout).foregroundStyle(Color.panelSecondary).lineLimit(1) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                PanelDivider()
            }
            ScrollViewReader { proxy in
                ScrollView {
                    // Only the rows in sight are made: a book can have thousands.
                    LazyVStack(alignment: .leading, spacing: 1) {
                        ForEach(contents.rows) { BookContentsRow(row: $0, folds: contents.folds, model: model) }
                    }
                    .padding(.vertical, 6)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { listHeight = $0 }
                }
                .frame(maxHeight: listHeight > 0 ? listHeight : nil)
                .onChange(of: here, initial: true) { was, now in
                    guard let now else { return }
                    if was == now { proxy.scrollTo(now, anchor: .center) } else { withAnimation(.easeInOut(duration: 0.2)) { proxy.scrollTo(now) } }
                }
            }
        }
        .frame(width: width)
        .frame(maxHeight: maxHeight, alignment: .top)
        .fixedSize(horizontal: false, vertical: true)
        .panelBackground(opacity: model.panelOpacity)
        .overlay(alignment: .trailing) {
            ResizeHandle(
                model: model, width: Binding(get: { model.treeWidth }, set: { model.treeWidth = $0 }), minWidth: 120, maxWidth: maxWidth, sign: 1)
        }
        .arrowCursorOnHover()
    }
}

private struct BookContentsRow: View {
    let row: BookContents.Row
    let folds: Bool
    let model: CoreModel
    @State private var near = false

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 2) {
            if folds {
                Button { model.foldInContents(row.line) } label: {
                    Image(systemName: "chevron.right")
                        .font(.caption2.weight(.semibold))
                        .rotationEffect(.degrees(row.open == true ? 90 : 0))
                        .foregroundStyle(Color.panelSecondary)
                        .frame(width: 16, height: 16)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .opacity(row.open == nil ? 0 : 1)
                .disabled(row.open == nil)
                .accessibilityLabel(row.open == true ? "Collapse \(row.title)" : "Expand \(row.title)")
                .accessibilityHidden(row.open == nil)
            }
            Text(row.title)
                .font(.callout.weight(row.here ? .semibold : .regular))
                .foregroundStyle(row.leads ? Color.primary : Color.panelSecondary)
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.leading, CGFloat(min(row.level, 8)) * 16 + 8)
        .padding(.trailing, 8)
        .padding(.vertical, 4)
        .background(row.here ? Color.accentColor.opacity(0.2) : Color.primary.opacity(near ? 0.07 : 0), in: RoundedRectangle(cornerRadius: 6))
        .padding(.horizontal, 6)
        .contentShape(Rectangle())
        .onTapGesture { model.goInContents(to: row.line) }
        .onHover { near = $0 }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(row.here ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction { model.goInContents(to: row.line) }
        .id(row.line)
    }
}
