import SwiftUI

/// What's above the part of the sidebar that scrolls, so that it's in sight as long as it's there, and needs no heading, since there's only ever one of each (the owner,
/// 2026-12-30): what's viewed together, and below it the files that are checked (2026-12-31). A click lists them. Each has an x that's always there, and they do different
/// things, which their tooltips say.
struct BrowsePinnedRows: View {
    let viewing: BrowseViewing?
    let checked: BrowseCheckedFiles
    let model: BrowseModel

    /// How many there are, and how high that is with the line below them.
    static func count(viewing: BrowseViewing?, checked: BrowseCheckedFiles) -> Int { (viewing == nil ? 0 : 1) + (checked.count > 0 ? 1 : 0) }
    static func height(_ rows: Int) -> CGFloat { rows == 0 ? 0 : CGFloat(rows) * (BrowsePinnedRow.height + 1) + 8 }

    var body: some View {
        VStack(spacing: 1) {
            if let viewing {
                BrowsePinnedRow(
                    icon: "rectangle.stack", label: "Viewing", name: viewing.name, here: viewing.here, help: viewing.says,
                    closeHelp: Self.closeHelp(viewing), list: { model.showViewing() }, close: { model.closeViewing() })
            }
            if checked.count > 0 {
                BrowsePinnedRow(
                    icon: "checkmark.circle", name: "Checked", count: checked.count, here: checked.here, help: "All files you've checked, in any folder",
                    closeHelp: "Uncheck All", list: { model.showChecked() }, close: { model.uncheckAll() }
                )
                .contextMenu { Button("Uncheck All") { model.uncheckAll() } }
            }
        }
        .padding(.vertical, 4)
    }

    static func closeHelp(_ viewing: BrowseViewing) -> String {
        viewing.from.isEmpty ? "Close these" : "Close these and go back to “\(viewing.from)”"
    }
}

private struct BrowsePinnedRow: View {
    let icon: String
    /// A word before the name that gives way when there's little room.
    var label = ""
    let name: String
    var count: Int?
    /// Browse lists them.
    let here: Bool
    let help: String
    let closeHelp: String
    let list: () -> Void
    let close: () -> Void
    static let height: CGFloat = 26

    private var spoken: String { ([label, name].filter { !$0.isEmpty }.joined(separator: " ")) + (count.map { ", \($0.formatted())" } ?? "") }

    var body: some View {
        HStack(spacing: 2) {
            Button(action: list) {
                HStack(spacing: 5) {
                    Image(systemName: icon).foregroundStyle(Color.accentColor).frame(width: 18)
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 4) {
                            if !label.isEmpty { Text(label).foregroundStyle(.secondary) }
                            Text(name)
                        }
                        Text(name).truncationMode(.middle)
                    }
                    .lineLimit(1)
                    Spacer(minLength: 0)
                    if let count { Text(count.formatted()).font(.system(size: 11).monospacedDigit()).foregroundStyle(.secondary).fixedSize() }
                }
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(help)
            .accessibilityLabel(spoken)
            .accessibilityAddTraits(here ? .isSelected : [])
            Button(action: close) {
                Image(systemName: "xmark").font(.system(size: 9, weight: .bold)).foregroundStyle(.secondary)
                    .frame(width: 16, height: 20)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(closeHelp)
            .accessibilityLabel(closeHelp)
        }
        .font(.system(size: 13))
        .padding(.leading, 7)
        .padding(.trailing, 5)
        .frame(height: Self.height)
        .background {
            // As a sidebar marks the place that's listed.
            if here { RoundedRectangle(cornerRadius: 6).fill(Color(nsColor: .unemphasizedSelectedContentBackgroundColor)) }
        }
        .padding(.horizontal, 5)
    }
}
