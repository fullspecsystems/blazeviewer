import AudioToolbox
import Foundation

/// The sounds that Finder makes when something goes to the Trash, and when that's undone (the owner, 2026-12-29). They're the Mac's own files and no copies
/// of them, so on a Mac without them it's silent. As system sounds they keep to "Play user interface sound effects" in System Settings and to the alert
/// volume.
///
/// The owner has picked both by ear. The files' names say little: the one that's called "move to trash" has trash cans ringing for seconds, and it isn't what
/// Finder plays.
enum TrashSound {
    case trash, undo

    var file: URL {
        let name = switch self {
        case .trash: "dock/drag to trash.aif"
        case .undo: "system/Volume Mount.aif"
        }
        let all = "/System/Library/Components/CoreAudio.component/Contents/SharedSupport/SystemSounds/"
        return URL(fileURLWithPath: all + name, isDirectory: false)
    }

    /// Delete never waits for a sound, so it's read and played on a queue of its own.
    private static let queue = DispatchQueue(label: "trash-sound", qos: .userInitiated)
    /// The last one that was played. A system sound has no stop, but it ends when it's given back.
    nonisolated(unsafe) private static var last: SystemSoundID = 0

    /// Somebody who deletes one after the other hears it begin again, and not five at once. An undo right after it cuts it off, too.
    func play() {
        Self.queue.async {
            if Self.last != 0 { AudioServicesDisposeSystemSoundID(Self.last) }
            Self.last = load() ?? 0
            if Self.last != 0 { AudioServicesPlaySystemSound(Self.last) }
        }
    }

    func load() -> SystemSoundID? {
        var sound: SystemSoundID = 0
        return AudioServicesCreateSystemSoundID(file as CFURL, &sound) == noErr ? sound : nil
    }
}
