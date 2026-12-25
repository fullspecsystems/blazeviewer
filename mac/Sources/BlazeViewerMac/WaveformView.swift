// The waveform of the song on screen (task #179), between its cover and the info line. The core says
// how high it is in every pixel and where all of it goes. Its peaks are behind its loudness, and a
// thin line is what hasn't been read yet.

import BlazeMacFfi
import SwiftUI

/// The outlines of the peaks and of the loudness, a column for every pixel.
struct WaveformColumns: Equatable {
    let key: UInt64
    let peaks: [Float]
    let levels: [Float]

    init() { (key, peaks, levels) = (0, [], []) }

    init(key: UInt64, _ said: RustVec<Float>) {
        let all = UnsafeBufferPointer(start: said.as_ptr(), count: Int(said.len()))
        self.key = key
        peaks = stride(from: 0, to: all.count, by: 2).map { all[$0] }
        levels = stride(from: 1, to: all.count, by: 2).map { all[$0] }
    }

    static func == (a: Self, b: Self) -> Bool { a.key == b.key }

    /// All around it, in a `size` whose left edge is at `origin` and its middle in the middle.
    static func outline(_ heights: [Float], at origin: CGPoint, _ size: CGSize) -> Path {
        let step = size.width / CGFloat(max(heights.count, 1))
        // Half a pixel up and down at least, so silence is a line.
        let half = heights.map { max(CGFloat($0) * size.height / 2, 0.5) }
        return Path { path in
            path.move(to: origin)
            for (i, h) in half.enumerated() {
                path.addLine(to: CGPoint(x: origin.x + CGFloat(i) * step, y: origin.y - h))
                path.addLine(to: CGPoint(x: origin.x + CGFloat(i + 1) * step, y: origin.y - h))
            }
            for (i, h) in half.enumerated().reversed() {
                path.addLine(to: CGPoint(x: origin.x + CGFloat(i + 1) * step, y: origin.y + h))
                path.addLine(to: CGPoint(x: origin.x + CGFloat(i) * step, y: origin.y + h))
            }
            path.closeSubpath()
        }
    }
}

/// The chapter or track that's playing.
struct PlayingTitle: Equatable {
    /// "3 of 9"
    let place: String
    let title: String

    init?(_ said: [String]) {
        guard said.count == 2 else { return nil }
        (place, title) = (said[0], said[1])
    }
}

struct Waveform: Equatable {
    var columns: WaveformColumns
    /// Instead of those, if that's what the person chose.
    var spectrogram: Spectrogram?
    /// Where chapters begin, from 0 to 1.
    var marks: [Float]
    /// How far it has been played, in points. Halves, so it isn't drawn again for less.
    var played: CGFloat?
    var size: CGSize
    /// How far it is above the bottom of the window.
    var bottom: CGFloat
    var title: PlayingTitle?
    var titleBottom: CGFloat
    var overCover: Bool

    init(
        columns: WaveformColumns, spectrogram: Spectrogram?, marks: [Float], played: Double?, size: CGSize,
        bottom: CGFloat, title: PlayingTitle?, titleBottom: CGFloat, overCover: Bool
    ) {
        self.columns = columns
        self.spectrogram = spectrogram
        self.marks = marks
        self.played = played.map { (CGFloat($0) * size.width * 2).rounded() / 2 }
        self.size = size
        self.bottom = bottom
        self.title = title
        self.titleBottom = titleBottom
        self.overCover = overCover
    }
}

/// Which frequencies are in the song. The core makes the picture, with a number that's another one
/// whenever the picture is.
struct Spectrogram: Equatable {
    let key: UInt64
    let image: CGImage

    init?(key: UInt64, pixels: [UInt8], rows: Int) {
        let width = pixels.count / 4 / max(rows, 1)
        guard width > 0, let data = CGDataProvider(data: Data(pixels) as CFData),
            let space = CGColorSpace(name: CGColorSpace.sRGB),
            let image = CGImage(
                width: width, height: rows, bitsPerComponent: 8, bitsPerPixel: 32,
                bytesPerRow: width * 4, space: space,
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                provider: data, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
        else { return nil }
        self.key = key
        self.image = image
    }

    static func == (a: Self, b: Self) -> Bool { a.key == b.key }
}

struct WaveformView: View {
    let waveform: Waveform
    let panelOpacity: Double

    private let padding = CGSize(width: 18, height: 14)
    /// How far the line for the current place stands out, above and below.
    private let reach: CGFloat = 8

    var body: some View {
        let picture = Canvas { context, canvas in
            let size = waveform.size
            let left = (canvas.width - size.width) / 2
            let middle = canvas.height / 2
            func fill(x: CGFloat, width: CGFloat, height: CGFloat, _ color: Color) {
                let bar = CGRect(
                    x: left + x, y: middle - height / 2, width: width, height: height)
                context.fill(Path(roundedRect: bar, cornerRadius: width / 2), with: .color(color))
            }
            if let spectrogram = waveform.spectrogram {
                let place = CGRect(
                    x: left, y: middle - size.height / 2, width: size.width, height: size.height)
                context.drawLayer { layer in
                    layer.clip(to: Path(roundedRect: place, cornerRadius: 4))
                    layer.draw(Image(decorative: spectrogram.image, scale: 1), in: place)
                }
            }
            if waveform.spectrogram == nil {
                let start = CGPoint(x: left, y: middle)
                let columns = waveform.columns
                let peaks = WaveformColumns.outline(columns.peaks, at: start, size)
                let levels = WaveformColumns.outline(columns.levels, at: start, size)
                let place = left + (waveform.played ?? 0)
                func draw(from: CGFloat, to: CGFloat, _ color: Color, peaks faint: Double, _ strong: Double) {
                    context.drawLayer { layer in
                        layer.clip(to: Path(CGRect(x: from, y: 0, width: to - from, height: canvas.height)))
                        layer.fill(peaks, with: .color(color.opacity(faint)))
                        layer.fill(levels, with: .color(color.opacity(strong)))
                    }
                }
                if place > left { draw(from: left, to: place, .accentColor, peaks: 0.45, 1) }
                draw(from: place, to: left + size.width, .primary, peaks: 0.3, 0.45)
            }
            for mark in waveform.marks {
                let x = CGFloat(mark) * size.width - 0.5
                fill(x: x, width: 1, height: size.height + reach, .primary.opacity(0.35))
            }
            if let played = waveform.played {
                fill(x: played - 1, width: 2, height: size.height + 2 * reach, .primary)
            }
        }
        // The line may be at either end.
        .frame(width: waveform.size.width + 4, height: waveform.size.height + 2 * reach)
        .padding(.horizontal, -2)
        .padding(.vertical, -reach)
        .accessibilityHidden(true)
        let bottom = waveform.title == nil ? waveform.bottom : waveform.titleBottom
        let whole = VStack(spacing: 0) {
            picture
            if let title = waveform.title {
                playing(title)
                    .frame(width: waveform.size.width, height: waveform.bottom - bottom, alignment: .bottom)
            }
        }
        if waveform.overCover {
            let below = waveform.title == nil ? padding.height : 8
            whole
                .padding(.horizontal, padding.width)
                .padding(.top, padding.height)
                .padding(.bottom, below)
                .panelBackground(cornerRadius: PanelMetrics.cornerRadius, opacity: panelOpacity)
                .padding(.bottom, bottom - below)
        } else {
            whole.padding(.bottom, bottom)
        }
    }

    private func playing(_ title: PlayingTitle) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(title.place)
                .font(.system(size: 12))
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .fixedSize()
            Text(title.title)
                .font(.system(size: 14, weight: .semibold))
                .truncationMode(.tail)
        }
        .lineLimit(1)
        .accessibilityElement(children: .combine)
    }
}
