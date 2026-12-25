// The waveform of the song on screen (task #179), between its cover and the info line. The core says
// how high each bar is and where all of it goes. A dot is a part that hasn't been read yet.

import SwiftUI

struct Waveform: Equatable {
    var bars: [Float]
    /// How many of them have been played. Whole ones, so it isn't drawn again for less.
    var playedBars: Int
    var size: CGSize
    /// How far it is above the bottom of the window.
    var bottom: CGFloat
    var overCover: Bool

    init(bars: [Float], played: Double, size: CGSize, bottom: CGFloat, overCover: Bool) {
        self.bars = bars
        playedBars = Int((played * Double(bars.count)).rounded())
        self.size = size
        self.bottom = bottom
        self.overCover = overCover
    }
}

struct WaveformView: View {
    let waveform: Waveform
    let panelOpacity: Double

    private let padding = CGSize(width: 18, height: 14)

    var body: some View {
        let picture = Canvas { context, size in
            let pitch = size.width / CGFloat(max(waveform.bars.count, 1))
            let width = pitch / 2
            for (i, level) in waveform.bars.enumerated() {
                let height = level < 0 ? 3 : max(CGFloat(level) * size.height, width)
                let bar = CGRect(
                    x: (CGFloat(i) + 0.25) * pitch, y: (size.height - height) / 2,
                    width: width, height: height
                )
                let color = i < waveform.playedBars ? Color.accentColor : .primary
                let strength = level < 0 ? 0.15 : i < waveform.playedBars ? 1 : 0.55
                context.fill(
                    Path(roundedRect: bar, cornerRadius: width / 2),
                    with: .color(color.opacity(strength))
                )
            }
        }
        .frame(width: waveform.size.width, height: waveform.size.height)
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
