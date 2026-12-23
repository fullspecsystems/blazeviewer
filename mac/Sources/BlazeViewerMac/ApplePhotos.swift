import Foundation

/// Shows a photo of the open library in Apple's Photos (task #88), through Photos' own AppleScript
/// command. macOS asks once whether Blaze may control Photos. Nothing in the library changes.
enum ApplePhotos {
    static let showTitle = "Show in Apple Photos"

    /// The photo's id goes in as an argument, so nothing in it can become part of the script.
    static let script = [
        "on run {photo}",
        "tell application \"Photos\"",
        "activate",
        "spotlight media item id photo",
        "end tell",
        "end run",
    ]

    /// What to tell someone when it didn't work. `nil` = it did.
    static func problem(status: Int32, said: String) -> String? {
        if status == 0 { return nil }
        // errAEEventNotPermitted: they said no, now or earlier.
        if said.contains("-1743") {
            return "To show photos in Apple Photos, allow it in System Settings, "
                + "under Privacy & Security > Automation"
        }
        return "Couldn’t show this photo in Apple Photos"
    }

    /// Off the main thread: Photos may have to start, and macOS may ask its question first.
    static func show(_ id: String) async -> String? {
        await Task.detached {
            let run = Process()
            run.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
            run.arguments = script.flatMap { ["-e", $0] } + [id]
            let said = Pipe()
            run.standardError = said
            run.standardOutput = FileHandle.nullDevice
            do { try run.run() } catch { return problem(status: 1, said: "") }
            let text = said.fileHandleForReading.readDataToEndOfFile()
            run.waitUntilExit()
            return problem(
                status: run.terminationStatus, said: String(decoding: text, as: UTF8.self))
        }.value
    }
}
