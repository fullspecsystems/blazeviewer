import SwiftUI

/// What's viewed together and isn't one folder: files, or several folders. It's above the part of the sidebar that scrolls, so that it's in sight as long as it's
/// there, and needs no heading, since there's only ever one (the owner, 2026-12-30). A click lists it, and its x goes back to the folder from before, in the
/// viewer, too.
struct BrowseViewingRow: View {
    let viewing: BrowseViewing
    let list: () -> Void
    let close: () -> Void
    static let height: CGFloat = 34

    var body: some View {
        HStack(spacing: 2) {
            Button(action: list) {
                HStack(spacing: 5) {
                    Image(systemName: "rectangle.stack").foregroundStyle(Color.accentColor).frame(width: 18)
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 4) {
                            Text("Viewing").foregroundStyle(.secondary)
                            Text(viewing.name)
                        }
                        Text(viewing.name).truncationMode(.middle)
                    }
                    .lineLimit(1)
                    Spacer(minLength: 0)
                }
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(viewing.says)
            .accessibilityLabel("Viewing \(viewing.name)")
            .accessibilityAddTraits(viewing.here ? .isSelected : [])
            Button(action: close) {
                Image(systemName: "xmark").font(.system(size: 9, weight: .bold)).foregroundStyle(.secondary)
                    .frame(width: 16, height: 20)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(Self.closeHelp(viewing))
            .accessibilityLabel(Self.closeHelp(viewing))
        }
        .font(.system(size: 13))
        .padding(.leading, 7)
        .padding(.trailing, 5)
        .frame(height: 26)
        .background {
            // As a sidebar marks the place that's listed.
            if viewing.here { RoundedRectangle(cornerRadius: 6).fill(Color(nsColor: .unemphasizedSelectedContentBackgroundColor)) }
        }
        .padding(.horizontal, 5)
        .frame(height: Self.height)
    }

    static func closeHelp(_ viewing: BrowseViewing) -> String {
        viewing.from.isEmpty ? "Close these" : "Close these and go back to “\(viewing.from)”"
    }
}
