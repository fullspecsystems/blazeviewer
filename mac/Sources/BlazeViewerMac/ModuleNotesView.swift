// The notes of a tracker module going by while it plays (task #294): a small card, the rows around the one
// that's heard, and how loud each channel is. The core says which rows, and where all of it goes.

import AppKit
import BlazeMacFfi
import SwiftUI

struct ModuleNotes: Equatable {
    struct Row: Equatable {
        /// `nil` before the pattern's beginning and after its end.
        var number: Int?
        /// All channels, so a letter's place says what it is.
        var text: String
    }

    let key: UInt64
    /// Letters for each channel, and between two of them.
    let cell: Int
    let gap: Int
    let bottom: CGFloat
    let cardBottom: CGFloat?
    let cardWidth: CGFloat
    let rows: [Row]
    let channels: [Int]
    /// Under the title: "ProTracker MOD (M.K.), 4 channels · 1:01", and the file's name.
    let lines: [String]

    init(_ said: ModuleNotesFfi, numbers: [Int32], texts: [String], channels: [UInt32], lines: [String]) {
        key = said.key
        cell = Int(said.cell)
        gap = Int(said.gap)
        bottom = CGFloat(said.bottom)
        cardBottom = said.card_bottom < 0 ? nil : CGFloat(said.card_bottom)
        cardWidth = CGFloat(said.card_width)
        rows = zip(numbers, texts).map { Row(number: $0 < 0 ? nil : Int($0), text: $1) }
        self.channels = channels.map(Int.init)
        self.lines = lines
    }

    /// Whether that's what this already is.
    func shows(_ said: ModuleNotesFfi) -> Bool {
        key == said.key && bottom == CGFloat(said.bottom) && cardWidth == CGFloat(said.card_width)
    }
}

struct ModuleNotesView: View {
    @Environment(\.colorScheme) private var scheme
    let notes: ModuleNotes
    let levels: [Float]
    let card: SongCard
    let opacity: Double

    // The core counts with these, too (`module_notes.rs`).
    private static let row: CGFloat = 21
    private static let head: CGFloat = 28
    private static let cardHeight: CGFloat = 80
    private static let numberLetters = 4
    private static let side: CGFloat = 10
    private static let font = NSFont.monospacedSystemFont(ofSize: 13, weight: .regular)
    private static let letter = ("0" as NSString).size(withAttributes: [.font: font]).width

    var body: some View {
        ZStack(alignment: .bottom) {
            if let bottom = notes.cardBottom {
                smallCard.padding(.bottom, bottom)
            }
            VStack(spacing: 0) {
                heads.frame(height: Self.head)
                rows.frame(height: CGFloat(notes.rows.count) * Self.row)
            }
            .frame(width: width)
            .padding(.bottom, notes.bottom)
            .accessibilityHidden(true)
        }
    }

    private var width: CGFloat {
        let cells = notes.channels.count * (notes.cell + notes.gap) - notes.gap
        return CGFloat(Self.numberLetters + cells) * Self.letter + 2 * Self.side
    }

    private func x(ofChannel i: Int) -> CGFloat {
        Self.side + CGFloat(Self.numberLetters + i * (notes.cell + notes.gap)) * Self.letter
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
                        .truncationMode(.middle)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10)
        .frame(width: notes.cardWidth, height: Self.cardHeight)
        .panelBackground(opacity: opacity)
        .accessibilityElement(children: .combine)
    }

    private var heads: some View {
        Canvas { context, _ in
            let wide = CGFloat(notes.cell) * Self.letter
            for (i, channel) in notes.channels.enumerated() {
                let x = x(ofChannel: i)
                let name = Text(notes.cell == 13 ? "Channel \(channel)" : "\(channel)")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.secondary)
                context.draw(name, at: CGPoint(x: x, y: 7), anchor: .leading)
                let level = CGFloat(i < levels.count ? levels[i] : 0)
                let bar = { (width: CGFloat) in
                    Path(roundedRect: CGRect(x: x, y: 17, width: width, height: 4), cornerRadius: 2)
                }
                context.fill(bar(wide), with: .color(.primary.opacity(0.08)))
                if level > 0.02 { context.fill(bar(max(level * wide, 4)), with: .color(.accentColor)) }
            }
        }
    }

    private var rows: some View {
        Canvas { context, size in
            let middle = notes.rows.count / 2
            for (i, row) in notes.rows.enumerated() {
                guard let number = row.number else { continue }
                let place = CGRect(x: 0, y: CGFloat(i) * Self.row, width: size.width, height: Self.row)
                let heard = i == middle
                let shape = Path(roundedRect: place.insetBy(dx: 0.5, dy: 0.5), cornerRadius: 5)
                if heard {
                    context.fill(shape, with: .color(.accentColor.opacity(0.25)))
                    context.stroke(shape, with: .color(.accentColor.opacity(0.6)), lineWidth: 1)
                } else if number % 4 == 0 {
                    context.fill(shape, with: .color(.primary.opacity(number % 16 == 0 ? 0.08 : 0.04)))
                }
                var line = context
                line.opacity = heard ? 1 : 1 - 0.55 * Double(abs(i - middle)) / Double(middle + 3)
                line.draw(
                    Text(written(row, number: number, heard: heard)),
                    at: CGPoint(x: Self.side, y: place.midY), anchor: .leading)
            }
        }
    }

    /// The row in its colors: note, instrument, volume and effect.
    private func written(_ row: ModuleNotes.Row, number: Int, heard: Bool) -> AttributedString {
        var line = AttributedString()
        func add(_ text: String, _ color: Color) {
            var run = AttributedString(text)
            run.foregroundColor = color
            line += run
        }
        let faint = Color.primary.opacity(0.2)
        // The system's orange is too pale to read on white.
        let instrument = scheme == .dark ? Color.orange : Color(red: 0.72, green: 0.34, blue: 0)
        add(String(format: "%3d ", number), heard ? .primary : .secondary)
        let letters = Array(row.text)
        let step = notes.cell + notes.gap
        for start in stride(from: 0, to: letters.count, by: step) {
            for (from, to, color) in [
                (0, 4, Color.primary), (4, 6, instrument), (6, 10, .accentColor), (10, step, .secondary),
            ] where start + from < letters.count {
                let part = String(letters[(start + from)..<min(start + min(to, step), letters.count)])
                let empty = part.allSatisfy { $0 == "." || $0 == " " }
                add(part.replacing(".", with: "·"), empty ? faint : color)
                if to >= step { break }
            }
        }
        line.font = .system(size: 13, design: .monospaced)
        return line
    }
}
