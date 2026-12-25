// A song without a cover (task #179): what it is, on a card in the panels' style, where the cover
// would be. The core says all of it. Like the archives' card it's the item's content, so it stays
// while someone moves fast.

import SwiftUI

struct SongCard: Equatable {
    /// "FLAC", for the icon.
    var format: String
    var title: String
    var artist: String
    var rows: [Row]
    /// The cover's room: its height, and how far it is above the bottom of the window.
    var height: CGFloat
    var bottom: CGFloat

    struct Row: Equatable, Identifiable {
        var label: String
        var value: String
        var id: String { label }
    }

    /// From the core's list: format, title, artist, then a label and a value for each row.
    init?(_ said: [String], height: CGFloat, bottom: CGFloat) {
        guard said.count >= 3 else { return nil }
        format = said[0]
        title = said[1]
        artist = said[2]
        rows = stride(from: 3, to: said.count - 1, by: 2).map {
            Row(label: said[$0], value: said[$0 + 1])
        }
        self.height = height
        self.bottom = bottom
    }
}

struct SongCardView: View {
    let card: SongCard
    let opacity: Double

    private static let width: CGFloat = 440
    private static let padding: CGFloat = 20

    var body: some View {
        // In a low window the rows go first. The info line has the most important ones.
        ViewThatFits(in: .vertical) {
            surface(rows: true)
            surface(rows: false)
        }
        .frame(maxWidth: Self.width)
        .padding(.horizontal, Layout.edge)
        .frame(height: card.height)
        .padding(.bottom, card.bottom)
    }

    private func surface(rows: Bool) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 18) {
                icon
                VStack(alignment: .leading, spacing: 3) {
                    Text(card.title)
                        .font(.title2.weight(.semibold))
                        .lineLimit(2)
                    if !card.artist.isEmpty {
                        Text(card.artist)
                            .font(.title3)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(Self.padding)
            if rows {
                PanelDivider()
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(card.rows) { row in
                        HStack(alignment: .firstTextBaseline, spacing: 12) {
                            Text(row.label)
                                .foregroundStyle(.secondary)
                                .frame(width: 84, alignment: .leading)
                            Text(row.value)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }
                        .font(.callout)
                        .accessibilityElement(children: .combine)
                    }
                }
                .padding(Self.padding)
            }
        }
        .panelBackground(opacity: opacity)
    }

    private var icon: some View { SongIcon(format: card.format, size: 68) }
}

/// The waveform mark with the format under it.
struct SongIcon: View {
    let format: String
    let size: CGFloat

    var body: some View {
        VStack(spacing: size * 0.07) {
            Image(systemName: InfoLineView.audioMark)
                .font(.system(size: size * 0.38, weight: .semibold))
                .foregroundStyle(.tint)
            Text(format)
                .font(.system(size: size * 0.18, weight: .bold))
                .lineLimit(1)
                .minimumScaleFactor(0.6)
                .padding(.horizontal, 4)
        }
        .frame(width: size, height: size)
        .background(.quaternary, in: RoundedRectangle(cornerRadius: PanelMetrics.cornerRadius - 6))
        .accessibilityHidden(true)
    }
}
