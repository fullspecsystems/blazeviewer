import AudioToolbox
import Foundation

/// The sounds that Finder makes when something goes to the Trash, and when that's undone (the owner, 2026-12-29). They're the Mac's own files and no copies
/// of them, so on a Mac without them it's silent. As system sounds they keep to "Play user interface sound effects" in System Settings and to the alert
/// volume.
///
/// Both are silent for now. The first try was the file that's called "move to trash", and it isn't what Finder plays: the owner heard trash cans ringing for
/// seconds. The files' names say little, so each has to be listened to beside Finder before it's put here.
enum TrashSound {
    case trash, undo

    private var name: String? {
        switch self {
        case .trash: nil
        case .undo: nil
        }
    }

    var file: URL? {
        let all = URL(fileURLWithPath: "/System/Library/Components/CoreAudio.component/Contents/SharedSupport/SystemSounds", isDirectory: true)
        return name.map { all.appending(path: $0) }
    }

    /// Delete never waits for a sound, so it's read and played on a queue of its own.
    private static let queue = DispatchQueue(label: "trash-sound", qos: .userInitiated)
    /// The last one that was played. A system sound has no stop, but it ends when it's given back.
    nonisolated(unsafe) private static var last: SystemSoundID = 0

    /// Somebody who deletes one after the other hears it begin again, and not five at once.
    func play() {
        guard file != nil else { return }
        Self.queue.async {
            if Self.last != 0 { AudioServicesDisposeSystemSoundID(Self.last) }
            Self.last = load() ?? 0
            if Self.last != 0 { AudioServicesPlaySystemSound(Self.last) }
        }
    }

    func load() -> SystemSoundID? {
        var sound: SystemSoundID = 0
        guard let file, AudioServicesCreateSystemSoundID(file as CFURL, &sound) == noErr else { return nil }
        return sound
    }
}
