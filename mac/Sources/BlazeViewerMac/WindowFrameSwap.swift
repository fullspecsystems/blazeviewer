import AppKit

/// Taking a window's title bar off, or putting it back, without AppKit using a view it has just freed.
///
/// A titled window and a borderless one have different frame views (the view at the top, which the content view sits
/// in), so `styleMask` replaces it when `.titled` comes or goes, and lets go of the old one. When that happens while
/// AppKit is laying that same view out, it goes on with the freed view once our code returns: Blaze crashed in
/// `-[NSView _layoutSubtreeWithOldSize:]` ("message sent to deallocated instance" of `NSThemeFrame`).
/// Our code runs inside the window's layout more often than it looks: SwiftUI calls `viewDidMoveToWindow` from there,
/// and a view's `layout()` after a resize or a change of screen.
@MainActor
enum WindowFrameSwap {
    /// How long the old frame view is kept. One turn of the run loop would do, since the layout that may be using
    /// it is on the stack right now. The rest is margin.
    static let keeps: TimeInterval = 1

    static func set(_ mask: NSWindow.StyleMask, on window: NSWindow) {
        let old = frameView(of: window)
        window.styleMask = mask
        guard let old, old !== frameView(of: window) else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + keeps) { withExtendedLifetime(old) {} }
    }

    static func frameView(of window: NSWindow) -> NSView? {
        var top = window.contentView
        while let above = top?.superview { top = above }
        return top
    }
}
