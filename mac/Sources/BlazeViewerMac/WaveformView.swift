// The waveform of the song on screen (task #179), between its cover and the info line, and the buttons that zoom into it
// (task #326). The core says where all of it goes. `WaveformStrip.swift` draws the waveform itself.

import AppKit
import SwiftUI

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
    /// Another number whenever the strip is another one.
    var key: UInt64
    var colored: Bool
    /// Instead of the strip, if that's what the person chose.
    var spectrogram: Spectrogram?
    var size: CGSize
    /// How far it is above the bottom of the window.
    var bottom: CGFloat
    var title: PlayingTitle?
    var titleBottom: CGFloat
    var overCover: Bool
}

/// What's around it: the buttons, and the way back after a jump.
struct WaveformTools: Equatable {
    /// They can be seen.
    var buttons: Bool
    var zoomed: Bool
    /// There's more to see closer up.
    var closer: Bool
    /// They go beside the waveform. In a narrow window they're on it.
    var beside: Bool
    /// The plus is above the minus.
    var stacked: Bool
    /// "42:10", or nothing.
    var back: String
    var backBeside: Bool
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
    let model: CoreModel
    let panelOpacity: Double

    private let padding = CGSize(width: 18, height: 14)

    var body: some View {
        let size = waveform.size
        let picture = ZStack(alignment: .top) {
            if let spectrogram = waveform.spectrogram {
                Image(decorative: spectrogram.image, scale: 1)
                    .resizable()
                    .frame(width: size.width, height: size.height)
                    .clipShape(RoundedRectangle(cornerRadius: 4))
                    .padding(.top, WaveformStripView.reach)
            }
            WaveformStrip(waveform: waveform, model: model)
                .frame(width: size.width, height: size.height + WaveformStripView.reach + WaveformStripView.below)
        }
        // The line and the times stand out.
        .padding(.top, -WaveformStripView.reach)
        .padding(.bottom, -WaveformStripView.below)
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

/// The plus and the minus, and the way back to "42:10". They come with the pointer, and stay while it's zoomed in.
struct WaveformToolsView: View {
    let waveform: Waveform
    let tools: WaveformTools
    let model: CoreModel

    private let gap: CGFloat = 14
    private let high: CGFloat = 28

    var body: some View {
        // As much as the core keeps for them.
        let left: CGFloat = tools.backBeside ? 116 : 0
        let right: CGFloat = !tools.beside ? 0 : tools.stacked ? 48 : 82
        ZStack {
            HStack(spacing: 0) {
                ZStack {
                    if !tools.back.isEmpty { wayBack.transition(.opacity) }
                }
                .frame(width: tools.backBeside ? left - gap : nil, alignment: .trailing)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, tools.backBeside ? 0 : 6)
            .frame(width: waveform.size.width + 2 * left)
            HStack(spacing: 0) {
                Spacer(minLength: 0)
                ZStack {
                    if tools.buttons { buttons.transition(.opacity) }
                }
                .frame(width: tools.beside ? right - gap : nil, alignment: .leading)
            }
            .padding(.horizontal, tools.beside ? 0 : 6)
            .frame(width: waveform.size.width + 2 * right)
        }
        .buttonStyle(.plain)
        .frame(height: waveform.size.height)
        .padding(.bottom, waveform.bottom)
        .animation(.easeOut(duration: 0.15), value: tools)
    }

    /// Only the time, to save room. The rest is said when somebody asks.
    private var wayBack: some View {
        Button {
            model.browse.leave()
            model.goBackInWaveform()
        } label: {
            HStack(spacing: 5) {
                Image(systemName: "arrow.uturn.backward")
                Text(tools.back).monospacedDigit()
            }
            .font(.callout)
            .lineLimit(1)
            .fixedSize()
            .padding(.horizontal, 10)
            .frame(height: high)
            .modifier(OverWaveform(shape: Capsule()))
        }
        .help("Back to \(tools.back)")
        .accessibilityLabel("Back to \(tools.back)")
    }

    private var buttons: some View {
        let closer = round("plus", "Zoom in", tools.closer) { model.zoomWaveform(closer: true) }
        let further = round("minus", "Zoom out", tools.zoomed) { model.zoomWaveform(closer: false) }
        return Group {
            if tools.stacked {
                VStack(spacing: 4) { closer; further }
            } else {
                HStack(spacing: 6) { further; closer }
            }
        }
    }

    private func round(_ symbol: String, _ name: String, _ works: Bool, _ act: @escaping () -> Void) -> some View {
        Button {
            model.browse.leave()
            act()
        } label: {
            Image(systemName: symbol)
                .font(.system(size: 12, weight: .semibold))
                .opacity(works ? 1 : 0.35)
                .frame(width: high, height: high)
                .modifier(OverWaveform(shape: Circle()))
        }
        .disabled(!works)
        .help(name)
        .accessibilityLabel("\(name) on the waveform")
    }
}

/// Translucent, and a little less so under the pointer.
private struct OverWaveform<S: InsettableShape>: ViewModifier {
    let shape: S
    @State private var hovered = false

    func body(content: Content) -> some View {
        content
            .foregroundStyle(.primary)
            .background(.regularMaterial.opacity(hovered ? 1 : 0.7), in: shape)
            .overlay(shape.strokeBorder(.separator, lineWidth: 0.5))
            .contentShape(shape)
            .onHover { hovered = $0 }
    }
}
