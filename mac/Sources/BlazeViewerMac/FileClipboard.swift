import AppKit

/// Files on the clipboard, as the Finder puts them there and takes them (task #360). It's only read when somebody pastes.
enum FileClipboard {
    /// Their paths, with a slash at the end of a folder's. So nobody has to ask a drive what's a folder.
    static func read(from pasteboard: NSPasteboard) -> [String] {
        let files = pasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL]
        return (files ?? []).map(path)
    }

    static func path(of url: URL) -> String {
        let path = url.path(percentEncoded: false)
        return url.hasDirectoryPath && !path.hasSuffix("/") ? path + "/" : path
    }

    /// Whether they're on it now. The names go along as text, for a text field.
    static func write(_ files: [String], to pasteboard: NSPasteboard) -> Bool {
        pasteboard.clearContents()
        return pasteboard.writeObjects(files.map { NSURL(fileURLWithPath: $0, isDirectory: $0.hasSuffix("/")) })
    }
}
