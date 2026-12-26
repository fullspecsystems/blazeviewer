// The notes of a tracker module going by while it plays (task #294): a small card, the rows around the one
// that's heard, and how loud each channel is. The core says which rows, and where all of it goes.

import AppKit
import BlazeMacFfi
import BlazeSong
import SwiftUI

struct ModuleNotes: Equatable {
    /// Letters for each channel, and between two of them.
    let cell: Int
    let gap: Int
    let bottom: CGFloat
    let cardBottom: CGFloat?
    let cardWidth: CGFloat
    let count: Int
    let channels: [Int]
    /// Under the title: "ProTracker MOD (M.K.), 4 channels · 1:01", and the file with its folders.
    let lines: [String]

    init(_ said: ModuleNotesFfi, count: Int, channels: [UInt32], lines: [String]) {
        cell = Int(said.cell)
        gap = Int(said.gap)
        bottom = CGFloat(said.bottom)
        cardBottom = said.card_bottom < 0 ? nil : CGFloat(said.card_bottom)
        cardWidth = CGFloat(said.card_width)
        self.count = count
        self.channels = channels.map(Int.init)
        self.lines = lines
    }

    /// Whether it's still in the same place.
    func isAt(_ said: ModuleNotesFfi) -> Bool {
        bottom == CGFloat(said.bottom) && cardWidth == CGFloat(said.card_width)
            && cardBottom == (said.card_bottom < 0 ? nil : CGFloat(said.card_bottom))
    }
}

struct ModuleNotesView: View {
    let notes: ModuleNotes
    /// Only for the levels.
    let model: CoreModel
    let card: SongCard
    let opacity: Double

    private static let cardHeight: CGFloat = 80

    var body: some View {
        ZStack(alignment: .bottom) {
            if let bottom = notes.cardBottom {
                smallCard.padding(.bottom, bottom)
            }
            VStack(spacing: 0) {
                ZStack {
                    names
                    LevelBars(
                        model: model,
                        places: notes.channels.indices.map(layout.x),
                        width: CGFloat(notes.cell) * NoteLayout.letter)
                }
                .frame(height: NoteLayout.head)
                NoteRows(model: model, notes: notes)
                    .frame(height: CGFloat(notes.count) * NoteLayout.row)
            }
            .frame(width: layout.width)
            .padding(.bottom, notes.bottom)
            .accessibilityHidden(true)
        }
    }

    private var layout: NoteLayout {
        NoteLayout(channels: notes.channels.count, cell: notes.cell, gap: notes.gap)
    }

    private var smallCard: some View {
        HStack(spacing: 14) {
            SongIcon(format: card.format, size: 60)
            VStack(alignment: .leading, spacing: 2) {
                Text(card.title).font(.title3.weight(.semibold)).lineLimit(1)
                ForEach(notes.lines, id: \.self) { line in
                    Text(line)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        // Of the path, the file's name is what has to stay.
                        .truncationMode(line == notes.lines.last ? .head : .middle)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10)
        .frame(width: notes.cardWidth, height: Self.cardHeight)
        .panelBackground(opacity: opacity)
        .accessibilityElement(children: .combine)
    }

    private var names: some View {
        Canvas { context, _ in
            for (i, channel) in notes.channels.enumerated() {
                let name = Text(notes.cell == 13 ? "Channel \(channel)" : "\(channel)")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.secondary)
                context.draw(name, at: CGPoint(x: layout.x(ofChannel: i), y: 7), anchor: .leading)
            }
        }
    }
}

/// The rows. Each is a layer that keeps its picture while it moves up, so only the one that comes in has to
/// be drawn, eight times a second or so.
private struct NoteRows: NSViewRepresentable {
    let model: CoreModel
    let notes: ModuleNotes

    func makeNSView(context: Context) -> NoteRowsView {
        let view = NoteRowsView()
        model.noteRows = view
        return view
    }

    func updateNSView(_ view: NoteRowsView, context: Context) {
        view.arrange(cell: notes.cell, gap: notes.gap)
        view.show(model.moduleRows)
    }
}

/// How loud each channel is. The bars move thirty times a second. As layers they cost a new width each,
/// where SwiftUI would go through the window's views every time.
private struct LevelBars: NSViewRepresentable {
    let model: CoreModel
    let places: [CGFloat]
    let width: CGFloat

    func makeNSView(context: Context) -> LevelBarsView {
        let view = LevelBarsView()
        model.levelBars = view
        return view
    }

    func updateNSView(_ view: LevelBarsView, context: Context) {
        view.arrange(places, width: width)
        view.show(model.moduleLevels)
    }
}
