import Foundation

/// Empties the Trash (task #379), by asking Finder to do it. Blaze can't look into the Trash itself without Full Disk Access, which it never asks for. macOS
/// asks once whether Blaze may control Finder.
enum FinderTrash {
    /// Somebody may leave Finder's own question open for a while, and a full Trash takes its time.
    static let script = [
        "with timeout of 3600 seconds",
        "tell application \"Finder\" to empty trash",
        "end timeout",
    ]

    enum Outcome: Equatable {
        case emptied, cancelled
        /// What to tell somebody.
        case failed(String)
    }

    static func outcome(status: Int32, said: String) -> Outcome {
        if status == 0 { return .emptied }
        // userCanceledErr: they said no to Finder.
        if said.contains("-128") { return .cancelled }
        // errAEEventNotPermitted: they said no to macOS, now or earlier.
        if said.contains("-1743") {
            return .failed("To empty the Trash from Blaze, allow Finder in System Settings, under Privacy & Security > Automation")
        }
        return .failed("Couldn’t empty the Trash")
    }

    /// Off the main thread, for the questions and for the work.
    static func empty() async -> Outcome {
        await Task.detached {
            let run = Process()
            run.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
            run.arguments = script.flatMap { ["-e", $0] }
            let said = Pipe()
            run.standardError = said
            run.standardOutput = FileHandle.nullDevice
            do { try run.run() } catch { return outcome(status: 1, said: "") }
            let text = said.fileHandleForReading.readDataToEndOfFile()
            run.waitUntilExit()
            return outcome(status: run.terminationStatus, said: String(decoding: text, as: UTF8.self))
        }.value
    }
}
