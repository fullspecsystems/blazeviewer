import AppKit
import BlazeMacFfi
import SwiftUI

/// The playback speed (task #201) between two arrows, like a video editor's shuttle control. The number
/// opens the list, and a double-click on it goes back to normal speed. Without room for the arrows only
/// the number stays.
struct SpeedControl: View {
    let model: CoreModel
    let arrows: Bool
    @State private var open = false
    @State private var openedAt = Date.distantPast
    @State private var hovering = false

    /// Both widths, for the bar's layout.
    static let number: CGFloat = 40
    static let withArrows: CGFloat = number + 48

    static let heading = "Speed (double-click for 1×)"

    static func rows(_ model: CoreModel) -> [TrackRow] {
        playback_speeds().enumerated().map { i, speed in
            TrackRow(id: i, label: label(speed), active: speed == model.playbackSpeed)
        }
    }

    static func label(_ speed: Float) -> String { playback_speed_label(speed).toString() }

    var body: some View {
        HStack(spacing: 0) {
            if arrows { arrow("backward.fill", "Play slower", "speed_slower") }
            Button(action: click) {
                Text(Self.label(model.playbackSpeed))
                    .font(.callout.weight(.semibold))
                    .monospacedDigit()
                    .foregroundStyle(model.playbackSpeed == 1 ? Color.primary : Color.accentColor)
                    .frame(width: Self.number, height: 26)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .onHover { hovering = $0 }
            .help("Playback speed (double-click for 1×)")
            .accessibilityLabel("Playback speed")
            .accessibilityValue(Self.label(model.playbackSpeed))
            .popover(isPresented: $open, arrowEdge: .top) {
                TrackPickerPopover(
                    title: Self.heading, rows: Self.rows(model), known: true, extrasStart: nil
                ) { row in
                    openedAt = .distantPast
                    model.setPlaybackSpeed(playback_speeds()[row])
                    open = false
                }
            }
            if arrows { arrow("forward.fill", "Play faster", "speed_faster") }
        }
        .onChange(of: model.movieSession) { _, _ in open = false }
        .onChange(of: open) { _, isOpen in
            model.pickerOpenChanged(isOpen)
            // The second click of a double-click can end up closing the list, not on the button.
            if !isOpen, hovering, quick { reset() }
        }
        .onDisappear { if open { model.pickerOpenChanged(false) } }
    }

    private var quick: Bool { Date.now.timeIntervalSince(openedAt) < NSEvent.doubleClickInterval }

    /// The first click opens the list at once. It doesn't wait to see whether there's a second.
    private func click() {
        if NSApp.currentEvent?.clickCount ?? 1 > 1 || quick {
            reset()
            open = false
        } else {
            openedAt = open ? .distantPast : .now
            open.toggle()
        }
    }

    private func reset() {
        openedAt = .distantPast
        model.setPlaybackSpeed(1)
    }

    private func arrow(_ symbol: String, _ label: String, _ action: String) -> some View {
        Button {
            model.browse.leave()
            model.menuAction(action)
        } label: {
            Image(systemName: symbol)
                .font(.system(size: 11))
                .frame(width: 24, height: 26)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(label)
        .accessibilityLabel(label)
    }
}
