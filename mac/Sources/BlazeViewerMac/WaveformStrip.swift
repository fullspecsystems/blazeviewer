// The waveform itself (task #326). The core paints a strip of it, wider than what's in view when it's zoomed in. It's drawn
// once, and while it plays the window server slides it along. So a waveform that goes by takes no work from Blaze.

import AppKit
import SwiftUI

struct WaveformStrip: NSViewRepresentable {
    let waveform: Waveform
    let model: CoreModel

    func makeNSView(context: Context) -> WaveformStripView {
        let view = WaveformStripView(model: model)
        model.waveformStrip = view
        return view
    }

    func updateNSView(_ view: WaveformStripView, context: Context) { view.show(waveform) }
}

/// Where the strip is, and how fast it goes.
struct WaveformPlace {
    /// Of which strip. The next one begins somewhere else.
    var key: UInt64
    /// Its left edge, in points from the waveform's.
    var strip: CGFloat
    var line: CGFloat?
    /// To the left, in points a second.
    var speed: CGFloat
}

/// What's drawn, and where that is right now. It's the core's.
@MainActor protocol WaveformSource: AnyObject {
    func waveformStripOfCore() -> (key: UInt64, width: CGFloat, marks: [CGFloat], times: [(CGFloat, String)])
    func waveformPicture(rows: Int, played: Bool, color: NSColor, strong: (Double, Double), dark: Bool) -> CGImage?
    func waveformPlaceOfCore() -> WaveformPlace
}

extension CoreModel: WaveformSource {}

final class WaveformStripView: NSView {
    /// How far the line for the current place stands out, above and below.
    static let reach: CGFloat = 8
    /// The room under the waveform, with the times in it.
    static let below: CGFloat = 14
    /// How long it slides along before it has to be told again.
    private static let slides: CFTimeInterval = 12

    private weak var model: WaveformSource?
    private var waveform: Waveform?
    /// The strip that's drawn.
    private var painted: UInt64 = 0
    private var place = WaveformPlace(key: 0, strip: 0, line: nil, speed: 0)
    /// Where the strip was, when, and how fast it has gone since.
    private var slide: (from: CGFloat, at: CFTimeInterval, speed: CGFloat)?

    /// What's played is on the left of the line, and what's to come on the right of it.
    let played = Half(), ahead = Half()
    private let marks = CALayer(), times = CALayer(), line = CALayer()

    /// A window on the strip.
    final class Half {
        let frame = CALayer(), strip = CALayer()

        init() {
            frame.masksToBounds = true
            frame.addSublayer(strip)
            strip.anchorPoint = .zero
        }
    }

    init(model: WaveformSource) {
        self.model = model
        super.init(frame: .zero)
        wantsLayer = true
        layer?.masksToBounds = true
        for one in [played.frame, ahead.frame, marks, times, line] { layer?.addSublayer(one) }
        for one in [marks, times] { one.anchorPoint = .zero }
        line.cornerRadius = 1
    }

    @available(*, unavailable) required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { false }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        paint()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        paint()
    }

    func show(_ new: Waveform) {
        guard new != waveform else { return }
        var old = waveform
        waveform = new
        old?.key = new.key
        // SwiftUI comes later than the core's word of where a new strip is, which has drawn it by then.
        if old != new || painted != new.key { paint() }
    }

    /// Draw the strip, its chapters and its times.
    private func paint() {
        guard let waveform, let model else { return }
        let scale = window?.backingScaleFactor ?? 2
        let size = waveform.size
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        let strip = model.waveformStripOfCore()
        painted = strip.key
        let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        var (accent, label) = (NSColor.controlAccentColor, NSColor.labelColor)
        effectiveAppearance.performAsCurrentDrawingAppearance {
            accent = NSColor.controlAccentColor.usingColorSpace(.sRGB) ?? accent
            label = NSColor.labelColor.usingColorSpace(.sRGB) ?? label
        }
        for (half, color, strong) in [(played, accent, (0.45, 1.0)), (ahead, label, (0.3, 0.45))] {
            let picture = waveform.spectrogram == nil
                ? model.waveformPicture(
                    rows: Int((size.height * scale).rounded()), played: half === played, color: color, strong: strong, dark: dark)
                : nil
            half.strip.contents = picture
            half.strip.bounds = CGRect(x: 0, y: 0, width: strip.width, height: size.height)
        }
        marks.sublayers = strip.marks.map { at in
            let mark = CALayer()
            mark.backgroundColor = label.withAlphaComponent(label.alphaComponent * 0.35).cgColor
            mark.frame = CGRect(x: at - 0.5, y: Self.below - Self.reach / 2, width: 1, height: size.height + Self.reach)
            return mark
        }
        let font = NSFont.monospacedDigitSystemFont(ofSize: 10, weight: .regular)
        times.sublayers = strip.times.map { at, text in
            let time = CATextLayer()
            time.string = NSAttributedString(
                string: text, attributes: [.font: font, .foregroundColor: label.withAlphaComponent(label.alphaComponent * 0.65)])
            time.contentsScale = scale
            time.alignmentMode = .center
            time.frame = CGRect(x: at - 30, y: 0, width: 60, height: 12)
            return time
        }
        line.backgroundColor = label.cgColor
        slide = nil
        // Where this strip is. Nobody may have said so yet.
        move(to: model.waveformPlaceOfCore())
    }

    /// The core says where it is. It's called often, and most of the time everything is on its way there already.
    func follow(_ new: WaveformPlace) {
        // A new strip and its place belong together. With the old one there, it would jump back for a moment.
        if new.key == painted { move(to: new) } else { paint() }
    }

    private func move(to new: WaveformPlace) {
        guard let size = waveform?.size else { return }
        let now = CACurrentMediaTime()
        let moved = new.line != place.line
        place = new
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        if moved || slide == nil {
            let at = min(max(new.line ?? 0, 0), size.width)
            played.frame.frame = CGRect(x: 0, y: Self.below, width: at, height: size.height)
            ahead.frame.frame = CGRect(x: at, y: Self.below, width: size.width - at, height: size.height)
            line.isHidden = new.line == nil
            line.frame = CGRect(
                x: (new.line ?? 0) - 1, y: Self.below - Self.reach, width: 2, height: size.height + 2 * Self.reach)
        }
        if let slide, !moved, slide.speed == new.speed, now - slide.at < Self.slides / 2 {
            let there = slide.from - slide.speed * (now - slide.at)
            // Half a point is nothing anybody sees, and a new start for that would be.
            if abs(there - new.strip) < 0.5 { return }
        }
        slide = (new.strip, now, new.speed)
        let origin = ahead.frame.frame.minX
        for (one, x) in [(played.strip, new.strip), (ahead.strip, new.strip - origin), (marks, new.strip), (times, new.strip)] {
            one.removeAnimation(forKey: "slide")
            one.position = CGPoint(x: x, y: 0)
            guard new.speed > 0 else { continue }
            let slide = CABasicAnimation(keyPath: "position.x")
            slide.fromValue = x
            slide.toValue = x - new.speed * Self.slides
            slide.duration = Self.slides
            one.add(slide, forKey: "slide")
        }
    }
}
