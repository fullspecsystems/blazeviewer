// The notes of a tracker module (task #294): the rows around the one that's heard, and how loud each channel
// is. Plain layers, because they change up to thirty times a second.

import AppKit

public struct NoteRow: Hashable, Sendable {
    /// `nil` before the pattern's beginning and after its end.
    public var number: Int?
    /// All channels, so a letter's place says what it is.
    public var text: String

    public init(number: Int?, text: String) {
        (self.number, self.text) = (number, text)
    }
}

/// Where the letters go. The core counts with these, too (`module_notes.rs`).
public struct NoteLayout: Equatable, Sendable {
    public static let row: CGFloat = 21
    /// The channels' names and levels, above the rows.
    public static let head: CGFloat = 28
    public static let side: CGFloat = 10
    static let numberLetters = 4
    static let font = NSFont.monospacedSystemFont(ofSize: 13, weight: .regular)
    public static let letter = ("0" as NSString).size(withAttributes: [.font: font]).width

    public let channels: Int
    /// Letters for each channel, and between two of them.
    public let cell: Int
    public let gap: Int

    public init(channels: Int, cell: Int, gap: Int) {
        (self.channels, self.cell, self.gap) = (channels, cell, gap)
    }

    public var width: CGFloat {
        let cells = channels * (cell + gap) - gap
        return CGFloat(Self.numberLetters + cells) * Self.letter + 2 * Self.side
    }

    public func x(ofChannel i: Int) -> CGFloat {
        Self.side + CGFloat(Self.numberLetters + i * (cell + gap)) * Self.letter
    }
}

/// The rows. Each is a layer that keeps its picture while it moves up, so only the one that comes in has to
/// be drawn, eight times a second or so.
public final class NoteRowsView: NSView {
    private var lines: [NoteRow: CALayer] = [:]
    private var rows: [NoteRow] = []
    private var letters = (cell: 0, gap: 0)
    private let heard = CALayer()

    override public var isFlipped: Bool { true }

    override public init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.masksToBounds = true
        heard.cornerRadius = 5
        heard.borderWidth = 1
        layer?.addSublayer(heard)
    }

    public required init?(coder: NSCoder) { nil }

    public func arrange(cell: Int, gap: Int) {
        guard letters != (cell, gap) else { return }
        letters = (cell, gap)
        again()
    }

    public func show(_ rows: [NoteRow]) {
        guard rows != self.rows || lines.isEmpty else { return }
        self.rows = rows
        let (height, middle) = (NoteLayout.row, rows.count / 2)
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

    override public func setFrameSize(_ size: NSSize) {
        let new = size != frame.size
        super.setFrameSize(size)
        if new { again() }
    }

    override public func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        again()
    }

    override public func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        again()
    }

    private func draw(_ row: NoteRow) -> CALayer {
        let line = CALayer()
        let scale = window?.backingScaleFactor ?? 2
        let size = CGSize(width: max(bounds.width, 1), height: NoteLayout.row)
        line.contentsScale = scale
        let (look, number) = (effectiveAppearance, row.number ?? 0)
        let text = written(row, number: number)
        // Never flipped: a layer's contents aren't either. It's drawn later, when another look may be current,
        // and it may not hold on to this view, which has it.
        let image = NSImage(size: size, flipped: false) { place in
            look.performAsCurrentDrawingAppearance {
                if number % 4 == 0 {
                    NSColor.labelColor.withAlphaComponent(number % 16 == 0 ? 0.08 : 0.04).setFill()
                    NSBezierPath(roundedRect: place, xRadius: 5, yRadius: 5).fill()
                }
                let high = text.size().height
                text.draw(at: CGPoint(x: NoteLayout.side, y: (place.height - high) / 2))
            }
            return true
        }
        line.contents = image.layerContents(forContentsScale: scale)
        layer?.addSublayer(line)
        return line
    }

    /// The row in its colors: note, instrument, volume and effect.
    private func written(_ row: NoteRow, number: Int) -> NSAttributedString {
        let line = NSMutableAttributedString()
        func add(_ text: String, _ color: NSColor) {
            line.append(NSAttributedString(string: text, attributes: [.font: NoteLayout.font, .foregroundColor: color]))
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

/// How loud each channel is. As layers, they cost a new width each.
public final class LevelBarsView: NSView {
    private var tracks: [CALayer] = []
    private var bars: [CALayer] = []
    private var places: [CGFloat] = []
    private var width: CGFloat = 0
    private var levels: [Float] = []

    override public var isFlipped: Bool { true }

    override public init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
    }

    public required init?(coder: NSCoder) { nil }

    public func arrange(_ places: [CGFloat], width: CGFloat) {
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

    public func show(_ levels: [Float]) {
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

    override public func viewDidChangeEffectiveAppearance() {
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
