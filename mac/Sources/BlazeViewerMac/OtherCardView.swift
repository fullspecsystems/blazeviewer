// The card of a file that Blaze can't show (task #452), while its row is selected in the file browser. It stands in the viewer in place of the photo from before: the row said one
// file and the viewer showed another. The core says what's on it (`other_card.rs`). Selecting a file never starts anything, and only the card's button opens one.

import AppKit
import SwiftUI

struct OtherCard: Decodable, Equatable {
    var name = ""
    /// "WordPerfect Document".
    var kind = ""
    /// "84 KB · May 17, 1996".
    var about = ""
    /// What could be found out: "Records" and "214".
    var rows: [[String]] = []
    var note = ""
    /// "Open in LibreOffice", or nothing.
    var open: String?

    /// The picture that the file's own program has put into it, from the core's pixels.
    static func picture(width: Int, rgba: Data) -> CGImage? {
        guard width > 0, !rgba.isEmpty, rgba.count % (width * 4) == 0, let provider = CGDataProvider(data: rgba as CFData) else { return nil }
        return CGImage(
            width: width, height: rgba.count / (width * 4), bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
            space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
            provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }
}

struct OtherCardView: View {
    let card: OtherCard
    let picture: CGImage?
    let opacity: Double
    let available: CGSize
    let onOpen: () -> Void

    private static let width: CGFloat = 320

    var body: some View {
        // In a low window the picture goes first, and then the facts. What the file is and the button stay.
        ViewThatFits(in: .vertical) {
            if picture != nil { whole(picture: true, rows: true) }
            whole(picture: false, rows: true)
            whole(picture: false, rows: false)
        }
        .frame(maxHeight: available.height)
    }

    private func whole(picture shows: Bool, rows: Bool) -> some View {
        VStack(spacing: 0) {
            Text(card.kind).font(.headline).lineLimit(1).truncationMode(.middle).padding(.horizontal, 14).frame(height: PanelMetrics.headerHeight)
            PanelDivider()
            if shows, let picture {
                Image(decorative: picture, scale: 1)
                    .resizable()
                    .interpolation(.high)
                    .scaledToFit()
                    .frame(maxWidth: Self.width - 28, maxHeight: 200)
                    .clipShape(RoundedRectangle(cornerRadius: 4))
                    .overlay { RoundedRectangle(cornerRadius: 4).strokeBorder(.separator) }
                    .padding(.top, 14)
            }
            HStack(spacing: 12) {
                Image(nsImage: BrowseIcon.of(name: card.name)).resizable().scaledToFit().frame(width: 52, height: 52).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(card.name).font(.title3).lineLimit(3).truncationMode(.middle)
                    // Its line is there from the start, so the card doesn't grow when the disk answers.
                    Text(card.about.isEmpty ? " " : card.about).font(.callout).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 13)
            if rows, !card.rows.isEmpty {
                PanelDivider()
                Grid(alignment: .topLeading, horizontalSpacing: 16, verticalSpacing: 5) {
                    ForEach(Array(card.rows.enumerated()), id: \.offset) { _, row in
                        GridRow {
                            Text(row.first ?? "").foregroundStyle(.secondary).fixedSize()
                            Text(row.last ?? "").lineLimit(2).frame(maxWidth: .infinity, alignment: .trailing).multilineTextAlignment(.trailing).textSelection(.enabled)
                        }
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
            }
            // Nothing is said about a file that may still turn out to be a text.
            if !card.note.isEmpty {
                PanelDivider()
                Text(card.note)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 11)
            }
            if let open = card.open {
                Button(action: onOpen) { Text(open).lineLimit(1).truncationMode(.middle).frame(maxWidth: .infinity) }
                    .controlSize(.large)
                    .buttonStyle(.borderedProminent)
                    .padding(.horizontal, 14)
                    .padding(.bottom, 14)
            }
        }
        .frame(width: min(Self.width, max(200, available.width)))
        .panelBackground(opacity: opacity)
        .arrowCursorOnHover()
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(card.name), \(card.kind)")
    }
}
