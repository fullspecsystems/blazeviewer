import AppKit

/// Whether the window is in the Mac's own full screen, or on its way in or out. Its size isn't the person's choice then, and
/// F leaves it instead of switching to Blaze's own (task #340).
struct NativeFullScreen {
    /// The way in or out takes under a second. AppKit tells only the window's delegate, which is SwiftUI's, when it fails,
    /// so this ends by itself.
    static let longest: TimeInterval = 3

    private var movingUntil: Date?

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
