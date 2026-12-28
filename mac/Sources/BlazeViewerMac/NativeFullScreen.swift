import AppKit

/// Whether the window is in the Mac's own full screen, or on its way in or out. Its size isn't the person's choice then, and
/// F leaves it instead of switching to Blaze's own (task #340).
struct NativeFullScreen {
    /// The way in or out takes under a second. AppKit tells only the window's delegate, which is SwiftUI's, when it fails,
    /// so this ends by itself.
    static let longest: TimeInterval = 3

    private var movingUntil: Date?
    /// Where the window was when it went in.
    private var windowed: NSRect?

    /// On the way in, before AppKit has resized the window.
    mutating func goesIn(from frame: NSRect) {
        windowed = frame
    }

    /// The screen the window is on when it starts to leave.
    private var leavesOn: NSRect?

    /// On the way out, while the window still fills its screen.
    mutating func goesOut(on screen: NSRect?) {
        leavesOn = screen
    }

    /// Where to put the window once it's out, if AppKit brought it back somewhere else: where it was when it went in
    /// (task #344). AppKit brings a window back to where the person last put it by hand. A frame Blaze set itself, like
    /// the remembered one at the start, doesn't count for it, so the window came back at SwiftUI's own size, and that
    /// was remembered. Nil when the window is there already. Nil, too, when too little of the old place is on the
    /// screen the window left full screen on: that screen has changed, or somebody moved the full screen to another
    /// display, and AppKit has found the window a place there. Answers once for each way in.
    mutating func frameToPutBack(from frame: NSRect) -> NSRect? {
        defer { (windowed, leavesOn) = (nil, nil) }
        guard let windowed, windowed != frame, let screen = leavesOn else { return nil }
        // Enough of it to see and to grab, as for the remembered window at the start.
        let seen = screen.intersection(windowed)
        return seen.width >= 100 && seen.height >= 40 ? windowed : nil
    }

    mutating func beginsToMove(at now: Date = Date()) {
        movingUntil = now.addingTimeInterval(Self.longest)
    }

    mutating func hasMoved() {
        movingUntil = nil
    }

    func isMoving(at now: Date = Date()) -> Bool {
        movingUntil.map { now < $0 } ?? false
    }

    func isOn(_ mask: NSWindow.StyleMask, at now: Date = Date()) -> Bool {
        mask.contains(.fullScreen) || isMoving(at: now)
    }
}
