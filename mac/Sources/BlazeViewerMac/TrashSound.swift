import AudioToolbox
import Foundation

/// The paper sound that Finder makes when something goes to the Trash, and when that's undone (the owner, 2026-12-29). It's the Mac's own file and no copy
/// of it, so on a Mac without that file it's silent. As a system sound it keeps to "Play user interface sound effects" in System Settings and to the
/// alert volume.
enum TrashSound {
    static let file = URL(
        fileURLWithPath: "/System/Library/Components/CoreAudio.component/Contents/SharedSupport/SystemSounds/finder/move to trash.aif", isDirectory: false)

    /// Delete never waits for a sound, so it's read and played on a queue of its own.
    private static let queue = DispatchQueue(label: "trash-sound", qos: .userInitiated)
    nonisolated(unsafe) private static var known: SystemSoundID?

    static func play() {
        queue.async {
            if known == nil { known = load() ?? 0 }
            if let sound = known, sound != 0 { AudioServicesPlaySystemSound(sound) }
        }
    }

    static func load() -> SystemSoundID? {
        var sound: SystemSoundID = 0
        return AudioServicesCreateSystemSoundID(file as CFURL, &sound) == noErr ? sound : nil
    }
}
