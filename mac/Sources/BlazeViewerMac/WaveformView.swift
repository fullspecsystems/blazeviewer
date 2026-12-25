// The waveform of the song on screen (task #179), between its cover and the info line. The core says
// how high each bar is and where all of it goes. A dot is a part that hasn't been read yet.

import SwiftUI

struct Waveform: Equatable {
    var bars: [Float]
    /// Instead of the bars, if that's what the person chose.
    var spectrogram: Spectrogram?
    /// Where chapters begin, from 0 to 1.
    var marks: [Float]
    /// How far it has been played, in points. Halves, so it isn't drawn again for less.
    var played: CGFloat?
    var size: CGSize
    /// How far it is above the bottom of the window.
    var bottom: CGFloat
    var overCover: Bool

    init(
        bars: [Float], spectrogram: Spectrogram?, marks: [Float], played: Double?, size: CGSize,
        bottom: CGFloat, overCover: Bool
    ) {
        self.bars = bars
        self.spectrogram = spectrogram
        self.marks = marks
        self.played = played.map { (CGFloat($0) * size.width * 2).rounded() / 2 }
        self.size = size
        self.bottom = bottom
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
            let pitch = size.width / CGFloat(max(waveform.bars.count, 1))
            let width = pitch / 2
            if let spectrogram = waveform.spectrogram {
                let place = CGRect(
                    x: left, y: middle - size.height / 2, width: size.width, height: size.height)
                context.drawLayer { layer in
                    layer.clip(to: Path(roundedRect: place, cornerRadius: 4))
                    layer.draw(Image(decorative: spectrogram.image, scale: 1), in: place)
                }
            }
            for (i, level) in waveform.bars.enumerated() where waveform.spectrogram == nil {
                let x = (CGFloat(i) + 0.25) * pitch
                let height = level < 0 ? 3 : max(CGFloat(level) * size.height, width)
                let color: Color = x < (waveform.played ?? 0) ? .accentColor : .primary.opacity(0.55)
                fill(x: x, width: width, height: height, level < 0 ? .primary.opacity(0.15) : color)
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
        if waveform.overCover {
            picture
                .padding(.horizontal, padding.width)
                .padding(.vertical, padding.height)
                .panelBackground(cornerRadius: PanelMetrics.cornerRadius, opacity: panelOpacity)
                .padding(.bottom, waveform.bottom - padding.height)
        } else {
            picture.padding(.bottom, waveform.bottom)
        }
    }
}
