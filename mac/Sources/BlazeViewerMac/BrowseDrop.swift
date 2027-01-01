import AppKit
import BlazeMacFfi

/// Files and folders dropped on a folder in Browse (task #360): on a folder's row or tile, on a folder in the sidebar, or
/// beside the rows for the folder that's listed. From Browse itself and from another program, such as Finder.
///
/// As in Finder: what's on the same drive is moved and what comes from another one is copied, Option copies and Command
/// moves. The core says what a drop would do (`BrowseModel.putDoes`) and does it (`put`), and Undo takes it back.
@MainActor
enum BrowseDrop {
    /// The keys that are held right now. A test has its own.
    static var keys: () -> NSEvent.ModifierFlags = { NSEvent.modifierFlags }

    /// What somebody asks for with the keys held.
    static func how(_ keys: NSEvent.ModifierFlags) -> BrowseModel.Put {
        keys.contains(.option) ? .copy : keys.contains(.command) ? .move : .usual
    }

    /// The most that a drag out of the list or the grid offers, to another folder of Browse and to another program. As with Finder's own files, whoever takes them decides: on the same drive
    /// Finder moves them, and to another one it copies. Option asks for a copy and Command for a move (the owner, 2026-12-31; until then other programs got copies only). What Finder has
    /// moved, Finder's Undo brings back.
    static let most: NSDragOperation = [.copy, .move, .generic]

    /// What a drag of these files offers. Out of a photo library they're copied and nothing else: its app would lose track of a photo that Finder moves away, and Blaze itself moves nothing
    /// out of one (task #256). The core says which those are, by the paths alone, as it does for Windows.
    static func offers(_ paths: [String]) -> NSDragOperation {
        let files = RustVec<RustString>()
        for path in paths { files.push(value: path.intoRustString()) }
        return files_may_be_moved_away(files) ? most : .copy
    }

    private static var offered: (drag: Int, what: NSDragOperation)?

    /// The same for a drag that has begun, by what it carries. That's read once for a drag, as it's asked again while the drag goes on, and thousands of files take a moment. A copy
    /// where it can't be read: whatever it is then, nothing leaves its folder.
    static func offers(_ session: NSDraggingSession) -> NSDragOperation {
        if let offered, offered.drag == session.draggingSequenceNumber { return offered.what }
        let paths = paths(on: session.draggingPasteboard)
        // Not kept, in case it was asked before the files were there.
        guard !paths.isEmpty else { return .copy }
        let what = offers(paths)
        offered = (session.draggingSequenceNumber, what)
        return what
    }

    /// The files on a pasteboard that Browse has written. It names them by their paths there, so no drive is asked.
    static func paths(on board: NSPasteboard) -> [String] {
        let urls = (board.pasteboardItems ?? []).compactMap { $0.string(forType: .fileURL) }.compactMap { URL(string: $0) }
        return urls.filter { $0.isFileURL && !($0 as NSURL).isFileReferenceURL() }.map(\.path)
    }

    /// What a drop would do: the sign for the pointer, and how the core is asked for it.
    struct Plan: Equatable {
        let sign: NSDragOperation
        let how: BrowseModel.Put
    }

    /// What dropping these into that folder would do, with these keys held. `nil`: nothing, and the sign says no.
    ///
    /// `allowed`: what whoever began the drag lets happen to its files. AppKit has the keys in it already: with Option held
    /// it's a copy alone, and with Command the "generic" one alone, which is a move to whoever takes the drop.
    static func plan(
        _ model: BrowseModel, _ files: [String], into folder: String, allowed: NSDragOperation, keys: NSEvent.ModifierFlags
    ) -> Plan? {
        guard !files.isEmpty, !folder.isEmpty else { return nil }
        var how = how(keys)
        var does = model.putDoes(files, into: folder, how)
        // Its files may be copied only. Then that's what a drop does, on the same drive, too.
        if does == .move, allowed.isDisjoint(with: [.move, .generic]) {
            guard allowed.contains(.copy) else { return nil }
            (how, does) = (.copy, model.putDoes(files, into: folder, .copy))
        }
        if does == .copy, !allowed.contains(.copy) { return nil }
        guard !does.isEmpty else { return nil }
        return Plan(sign: does == .move && !allowed.contains(.move) ? .generic : does, how: how)
    }

    /// What a drag carries: files and folders by their paths. A folder's has a slash at its end, which is how the core
    /// knows one without asking the drive.
    struct Dragged: Equatable {
        var paths: [String] = []
        /// The folders among them, without the slash.
        var folders: [String] = []
    }

    private static var read: (drag: Int, what: Dragged)?

    /// Read once for a drag and kept until the next one. This is asked with every move of the mouse, and Finder names
    /// its files by a number that only the drive can turn into a path.
    static func dragged(_ info: any NSDraggingInfo) -> Dragged {
        if let read, read.drag == info.draggingSequenceNumber { return read.what }
        let found = info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true])
        var what = Dragged()
        for url in found as? [URL] ?? [] {
            let real = (url as NSURL).isFileReferenceURL() ? (url as NSURL).filePathURL ?? url : url
            let path = real.path
            guard !path.isEmpty else { continue }
            if real.hasDirectoryPath {
                what.folders.append(path)
                what.paths.append(path.hasSuffix("/") ? path : path + "/")
            } else {
                what.paths.append(path)
            }
        }
        read = (info.draggingSequenceNumber, what)
        return what
    }
}
