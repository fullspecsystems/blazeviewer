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

/// How high the song sounds, as colors from left to right.
struct WaveformColors: Equatable {
    let key: UInt64
    let dark: Gradient
    let light: Gradient

    init(key: UInt64, _ colors: (Bool) -> RustVec<UInt8>) {
        let gradient = { (said: RustVec<UInt8>) in
            let all = Array(said)
            return Gradient(
                colors: stride(from: 0, to: all.count - 2, by: 3).map {
                    Color(
                        .sRGB, red: Double(all[$0]) / 255, green: Double(all[$0 + 1]) / 255,
                        blue: Double(all[$0 + 2]) / 255)
                })
        }
        (self.key, dark, light) = (key, gradient(colors(true)), gradient(colors(false)))
    }

    static func == (a: Self, b: Self) -> Bool { a.key == b.key }
}

struct Waveform: Equatable {
    var columns: WaveformColumns
    var colors: WaveformColors?
    /// Instead of those, if that's what the person chose.
    var spectrogram: Spectrogram?
    /// Where chapters begin, from 0 to 1.
    var marks: [Float]
    var size: CGSize
    /// How far it is above the bottom of the window.
    var bottom: CGFloat
    var title: PlayingTitle?
    var titleBottom: CGFloat
    var overCover: Bool

    /// How far it has been played, in points. Halves, so it doesn't move for less.
    func points(_ played: Double) -> CGFloat { (CGFloat(played) * size.width * 2).rounded() / 2 }

    init(
        columns: WaveformColumns, colors: WaveformColors?, spectrogram: Spectrogram?, marks: [Float], size: CGSize, bottom: CGFloat, title: PlayingTitle?, titleBottom: CGFloat, overCover: Bool
    ) {
        self.columns = columns
        self.colors = colors
        self.spectrogram = spectrogram
        self.marks = marks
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

/// The song's outline in one color, or in its own. Its thousands of corners are only drawn when the song or the place
/// changes, not when it plays.
private struct WaveformShape: View, Equatable {
    @Environment(\.colorScheme) private var scheme
    let columns: WaveformColumns
    var colors: WaveformColors?
    let size: CGSize
    let color: Color
    let faint: Double
    let strong: Double

    nonisolated static func == (a: Self, b: Self) -> Bool {
        a.columns == b.columns && a.colors == b.colors && a.size == b.size && a.color == b.color
            && a.faint == b.faint && a.strong == b.strong
    }

    var body: some View {
        Canvas { context, canvas in
            let start = CGPoint(x: 0, y: canvas.height / 2)
            let outline = { WaveformColumns.outline($0, at: start, size) }
            var shading = GraphicsContext.Shading.color(color)
            if let colors {
                shading = .linearGradient(
                    scheme == .dark ? colors.dark : colors.light, startPoint: start,
                    endPoint: CGPoint(x: size.width, y: start.y))
            }
            for (columns, opacity) in [(columns.peaks, faint), (columns.levels, strong)] {
                var layer = context
                layer.opacity = opacity
                layer.fill(outline(columns), with: shading)
            }
        }
        .frame(width: size.width)
    }
}

/// What's played and what isn't, and the line between them. The only part that looks at the place, which
/// changes all the time.
private struct WaveformProgress: View {
    let waveform: Waveform
    let model: CoreModel
    let reach: CGFloat

    var body: some View {
        let (size, played) = (waveform.size, model.songPlayed.map(waveform.points))
        ZStack(alignment: .leading) {
            if waveform.spectrogram == nil {
                let place = min(max(played ?? 0, 0), size.width)
                let colored = waveform.colors != nil
                // In color, what's to come is what someone looks at, and what's over steps back.
                shape(.accentColor, 0.45, 1).frame(width: place, alignment: .leading).clipped()
                    .opacity(colored ? 0.38 : 1)
                shape(.primary, colored ? 0.45 : 0.3, colored ? 1 : 0.45)
                    .frame(width: size.width - place, alignment: .trailing).clipped()
                    .offset(x: place)
            }
            if let played {
                Capsule().fill(.primary)
                    .frame(width: 2, height: size.height + 2 * reach)
                    .offset(x: played - 1)
            }
        }
        .frame(width: size.width, alignment: .leading)
    }

    private func shape(_ color: Color, _ faint: Double, _ strong: Double) -> some View {
        WaveformShape(
            columns: waveform.columns, colors: waveform.colors, size: waveform.size, color: color, faint: faint,
            strong: strong
        )
        .equatable()
    }
}

struct WaveformView: View {
    let waveform: Waveform
    let model: CoreModel
    let panelOpacity: Double

    private let padding = CGSize(width: 18, height: 14)
    /// How far the line for the current place stands out, above and below.
    private let reach: CGFloat = 8

    var body: some View {
        let size = waveform.size
        let picture = ZStack(alignment: .leading) {
            if let spectrogram = waveform.spectrogram {
                Image(decorative: spectrogram.image, scale: 1)
                    .resizable()
                    .frame(width: size.width, height: size.height)
                    .clipShape(RoundedRectangle(cornerRadius: 4))
            }
            WaveformProgress(waveform: waveform, model: model, reach: reach)
            ForEach(Array(waveform.marks.enumerated()), id: \.offset) { _, mark in
                Rectangle().fill(.primary.opacity(0.35))
                    .frame(width: 1, height: size.height + reach)
                    .offset(x: CGFloat(mark) * size.width - 0.5)
            }
        }
        // The line may be at either end.
        .frame(width: size.width, height: size.height + 2 * reach)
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
