import AppKit

/// Whether a window is fitted into its screen when the screens change (`CoreModel.clampToScreenNow`): one that has
/// become larger than the screen's visible part, after a display was taken away or its resolution changed.
enum ScreenFit {
    enum State {
        /// An ordinary window.
        case window
        /// Blaze's own full screen, which owns its frame.
        case fMode
        /// The Mac's own full screen. AppKit sizes that window, taller than what the screen calls visible there, and a
        /// fit shrank it by the menu bar's height for a moment each time the window went in (task #344).
        case macFullScreen
        /// On the way into Blaze's F mode or out of it. Hiding the menu bar and the Dock, and letting them back, is a
        /// change of the screen to AppKit. On the way out the window is still as large as the screen at that moment, and
        /// the fit animated it into the visible part, eight steps on the app's own thread, before the window got its
        /// own frame (task #346). The frame it gets fits already.
        case switchingMode
    }

    /// Where the window of Blaze's own full screen has to go when the screens have changed. `nil`: it's there. That mode only took the screen's size on the way in, so after
    /// a monitor was plugged into a laptop the window stood in its bottom left corner, as large as the laptop's display (the owner, 2026-12-31).
    static func filling(_ frame: NSRect, screen: NSRect?) -> NSRect? {
        guard let screen, !screen.isEmpty, frame != screen else { return nil }
        return screen
    }

    static func isNeeded(for frame: NSRect, in visible: NSRect, state: State) -> Bool {
        state == .window && (frame.width > visible.width || frame.height > visible.height)
    }
}
