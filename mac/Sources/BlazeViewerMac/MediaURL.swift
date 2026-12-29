import AppKit

extension URL {
    /// The address of a file. `URL(fileURLWithPath:)` asks the disk whether the path is a folder, and on the app's own
    /// thread that's a trip to the share for every photo. On one that has stopped answering, the window stood still
    /// (task #317). What Blaze shows is a file, so nobody has to ask.
    static func media(_ path: String) -> URL {
        URL(fileURLWithPath: path, isDirectory: false)
    }
}

/// How the window's title bar gets the file it stands for: the icon to drag, and the folders on a ⌘-click.
///
/// At the moment the icon is set, AppKit asks the disk about the file and about every folder above it, on the app's own
/// thread: six questions for a file three folders deep. Asking first from another thread doesn't spare it that. It asks
/// all the same, and only gets its answers from memory where the system keeps them.
enum TitleBarFile: Equatable {
    /// Nothing open, or something inside an archive.
    case none
    /// A file on this Mac's own disk.
    case now(URL)
    /// A file on another drive of this Mac, which may have to wake up first (task #317): once somebody has stayed on
    /// it and another thread has had an answer. After that the drive answers from memory.
    case onceItAnswers(URL)
    /// A file on a share (task #345). There each of those questions can be a trip, also a moment after one was
    /// answered, and a share that has stopped answering holds the window. macOS shows the icon only while the pointer
    /// is over the title, so nobody needs it before: it's set once the pointer is there and another thread has had an
    /// answer, and whoever only looks at photos asks the share nothing for it.
    case whenPointedAt(URL)

    /// `pointerSeenOverTitle`: whether the canvas reaches under the title bar, which it does while the toolbar is
    /// see-through. Where it doesn't, nobody knows when the pointer is over the title, and a file on a share goes the
    /// way of one on another drive, as it did before.
    static func of(_ path: String, elsewhere: Bool, onShare: Bool, pointerSeenOverTitle: Bool) -> TitleBarFile {
        if path.isEmpty { return .none }
        if onShare && pointerSeenOverTitle { return .whenPointedAt(.media(path)) }
        return elsewhere || onShare ? .onceItAnswers(.media(path)) : .now(.media(path))
    }

    /// Where the title is, across the title bar, counted from the window's left edge: from the three round buttons
    /// (`lights` is where they end) over the icon's place and the longer of the title's two lines. An estimate from
    /// what the window says about itself, since the title's own view is AppKit's. The toolbar's buttons to the right
    /// of it don't count: somebody who clicks through photos there isn't after the icon.
    static func titleSpan(after lights: CGFloat, title: String, subtitle: String) -> ClosedRange<CGFloat> {
        let first = (title as NSString).size(withAttributes: [.font: NSFont.titleBarFont(ofSize: 0)]).width
        let second = (subtitle as NSString).size(
            withAttributes: [.font: NSFont.systemFont(ofSize: NSFont.smallSystemFontSize)]
        ).width
        // The gap after the buttons, the icon with its own gap, and a little past the text's end.
        return lights...(lights + 14 + 22 + max(first, second).rounded(.up) + 12)
    }
}
