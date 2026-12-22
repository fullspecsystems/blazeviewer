import Foundation

/// Keeps the screen on while a video or slideshow plays. AVPlayer does this by itself, but the videos Blaze
/// plays through FFmpeg need it.
@MainActor
final class DisplayAwake {
    private var activity: (any NSObjectProtocol)?

    var isOn: Bool { activity != nil }

    func set(_ on: Bool) {
        guard on != isOn else { return }
        if let activity {
            ProcessInfo.processInfo.endActivity(activity)
            self.activity = nil
        } else {
            activity = ProcessInfo.processInfo.beginActivity(
                options: .idleDisplaySleepDisabled, reason: "Playing a video or slideshow")
        }
    }
}
