// The waveform of the song on screen (task #179), between its cover and the info line. The core says
// how high each bar is and where all of it goes. A dot is a part that hasn't been read yet.

import SwiftUI

struct Waveform: Equatable {
    var bars: [Float]
    /// Where chapters begin, from 0 to 1.
    var marks: [Float]
    /// How far it has been played, in points. Halves, so it isn't drawn again for less.
    var played: CGFloat?
    var size: CGSize
    /// How far it is above the bottom of the window.
    var bottom: CGFloat
    var overCover: Bool

    init(
        bars: [Float], marks: [Float], played: Double?, size: CGSize, bottom: CGFloat,
        overCover: Bool
    ) {
        self.bars = bars
        self.marks = marks
        self.played = played.map { (CGFloat($0) * size.width * 2).rounded() / 2 }
        self.size = size
        self.bottom = bottom
        self.overCover = overCover
    }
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
            for (i, level) in waveform.bars.enumerated() {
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
