import Foundation

extension URL {
    /// The address of a file. `URL(fileURLWithPath:)` asks the disk whether the path is a folder, and on the app's own
    /// thread that's a trip to the share for every photo. On one that has stopped answering, the window stood still
    /// (task #317). What Blaze shows is a file, so nobody has to ask.
    static func media(_ path: String) -> URL {
        URL(fileURLWithPath: path, isDirectory: false)
    }
}
