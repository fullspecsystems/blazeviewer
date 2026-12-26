// The notes of a tracker module going by while it plays (task #294): a small card, the rows around the one
// that's heard, and how loud each channel is. The core says which rows, and where all of it goes.

import AppKit
import BlazeMacFfi
import SwiftUI

struct ModuleNotes: Equatable {
    struct Row: Hashable {
        /// `nil` before the pattern's beginning and after its end.
        var number: Int?
        /// All channels, so a letter's place says what it is.
        var text: String
    }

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

    // The core counts with these, too (`module_notes.rs`).
    fileprivate static let row: CGFloat = 21
    private static let head: CGFloat = 28
    private static let cardHeight: CGFloat = 80
    private static let numberLetters = 4
    fileprivate static let side: CGFloat = 10
    private static let font = NSFont.monospacedSystemFont(ofSize: 13, weight: .regular)
    fileprivate static let letter = ("0" as NSString).size(withAttributes: [.font: font]).width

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
                        places: notes.channels.indices.map { Self.x(ofChannel: $0, notes) },
                        width: CGFloat(notes.cell) * Self.letter)
                }
                .frame(height: Self.head)
                NoteRows(model: model, notes: notes)
                    .frame(height: CGFloat(notes.count) * Self.row)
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

    fileprivate static func x(ofChannel i: Int, _ notes: ModuleNotes) -> CGFloat {
        side + CGFloat(numberLetters + i * (notes.cell + notes.gap)) * letter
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
                context.draw(name, at: CGPoint(x: Self.x(ofChannel: i, notes), y: 7), anchor: .leading)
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

final class NoteRowsView: NSView {
    private var lines: [ModuleNotes.Row: CALayer] = [:]
    private var rows: [ModuleNotes.Row] = []
    private var letters = (cell: 0, gap: 0)
    private let heard = CALayer()
    private static let font = NSFont.monospacedSystemFont(ofSize: 13, weight: .regular)

    override var isFlipped: Bool { true }

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.masksToBounds = true
        heard.cornerRadius = 5
        heard.borderWidth = 1
        layer?.addSublayer(heard)
    }

    required init?(coder: NSCoder) { nil }

    fileprivate func arrange(cell: Int, gap: Int) {
        guard letters != (cell, gap) else { return }
        letters = (cell, gap)
        again()
    }

    func show(_ rows: [ModuleNotes.Row]) {
        guard rows != self.rows || lines.isEmpty else { return }
        self.rows = rows
        let (height, middle) = (ModuleNotesView.row, rows.count / 2)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        var gone = lines
        for (i, row) in rows.enumerated() where row.number != nil {
            let line = gone.removeValue(forKey: row) ?? draw(row)
            lines[row] = line
            line.frame = CGRect(x: 0, y: CGFloat(i) * height, width: bounds.width, height: height)
            line.opacity = i == middle ? 1 : 1 - 0.55 * Float(abs(i - middle)) / Float(middle + 3)
        }
        for (row, line) in gone {
            line.removeFromSuperlayer()
            lines[row] = nil
        }
        heard.frame = CGRect(x: 0, y: CGFloat(middle) * height, width: bounds.width, height: height)
        CATransaction.commit()
    }

    /// Another width, color or display: all of them have to be drawn again.
    private func again() {
        lines.values.forEach { $0.removeFromSuperlayer() }
        lines = [:]
        effectiveAppearance.performAsCurrentDrawingAppearance {
            heard.backgroundColor = NSColor.controlAccentColor.withAlphaComponent(0.25).cgColor
            heard.borderColor = NSColor.controlAccentColor.withAlphaComponent(0.6).cgColor
        }
        show(rows)
    }

    override func setFrameSize(_ size: NSSize) {
        let new = size != frame.size
        super.setFrameSize(size)
        if new { again() }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        again()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        again()
    }

    private func draw(_ row: ModuleNotes.Row) -> CALayer {
        let line = CALayer()
        let scale = window?.backingScaleFactor ?? 2
        let size = CGSize(width: max(bounds.width, 1), height: ModuleNotesView.row)
        line.contentsScale = scale
        effectiveAppearance.performAsCurrentDrawingAppearance {
            // Never flipped: a layer's contents aren't either.
            let image = NSImage(size: size, flipped: false) { place in
                let number = row.number ?? 0
                if number % 4 == 0 {
                    NSColor.labelColor.withAlphaComponent(number % 16 == 0 ? 0.08 : 0.04).setFill()
                    NSBezierPath(roundedRect: place, xRadius: 5, yRadius: 5).fill()
                }
                let text = self.written(row, number: number)
                let high = text.size().height
                text.draw(at: CGPoint(x: ModuleNotesView.side, y: (place.height - high) / 2))
                return true
            }
            line.contents = image.layerContents(forContentsScale: scale)
        }
        layer?.addSublayer(line)
        return line
    }

    /// The row in its colors: note, instrument, volume and effect.
    private func written(_ row: ModuleNotes.Row, number: Int) -> NSAttributedString {
        let line = NSMutableAttributedString()
        func add(_ text: String, _ color: NSColor) {
            line.append(NSAttributedString(string: text, attributes: [.font: Self.font, .foregroundColor: color]))
        }
        let faint = NSColor.labelColor.withAlphaComponent(0.2)
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        // The system's orange is too pale to read on white.
        let instrument = dark ? NSColor.systemOrange : NSColor(srgbRed: 0.72, green: 0.34, blue: 0, alpha: 1)
        add(String(format: "%3d ", number), .secondaryLabelColor)
        let all = Array(row.text)
        let step = letters.cell + letters.gap
        for start in stride(from: 0, to: all.count, by: max(step, 1)) {
            for (from, to, color) in [
                (0, 4, NSColor.labelColor), (4, 6, instrument), (6, 10, .controlAccentColor),
                (10, step, .secondaryLabelColor),
            ] where start + from < all.count {
                let part = String(all[(start + from)..<min(start + min(to, step), all.count)])
                let empty = part.allSatisfy { $0 == "." || $0 == " " }
                add(part.replacing(".", with: "·"), empty ? faint : color)
                if to >= step { break }
            }
        }
        return line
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

final class LevelBarsView: NSView {
    private var tracks: [CALayer] = []
    private var bars: [CALayer] = []
    private var places: [CGFloat] = []
    private var width: CGFloat = 0
    private var levels: [Float] = []

    override var isFlipped: Bool { true }

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
    }

    required init?(coder: NSCoder) { nil }

    fileprivate func arrange(_ places: [CGFloat], width: CGFloat) {
        guard places != self.places || width != self.width else { return }
        (self.places, self.width) = (places, width)
        (tracks + bars).forEach { $0.removeFromSuperlayer() }
        (tracks, bars) = (places.map { _ in CALayer() }, places.map { _ in CALayer() })
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for (x, (track, bar)) in zip(places, zip(tracks, bars)) {
            for one in [track, bar] {
                one.anchorPoint = .zero
                one.position = CGPoint(x: x, y: 17)
                one.bounds = CGRect(x: 0, y: 0, width: width, height: 4)
                one.cornerRadius = 2
                layer?.addSublayer(one)
            }
            bar.isHidden = true
        }
        CATransaction.commit()
        levels = []
        paint()
    }

    func show(_ levels: [Float]) {
        guard levels != self.levels else { return }
        self.levels = levels
        CATransaction.begin()
        CATransaction.setDisableActions(true)  // gliding would have the whole window put together twice as often
        for (i, bar) in bars.enumerated() {
            let level = CGFloat(i < levels.count ? levels[i] : 0)
            bar.isHidden = level <= 0.02
            bar.bounds.size.width = max(level * width, 4)
        }
        CATransaction.commit()
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        paint()
    }

    private func paint() {
        effectiveAppearance.performAsCurrentDrawingAppearance {
            let track = NSColor.labelColor.withAlphaComponent(0.08).cgColor
            let bar = NSColor.controlAccentColor.cgColor
            tracks.forEach { $0.backgroundColor = track }
            bars.forEach { $0.backgroundColor = bar }
        }
    }
}
