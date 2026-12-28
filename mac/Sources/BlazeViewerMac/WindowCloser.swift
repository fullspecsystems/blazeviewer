import AppKit

/// The viewer's close button and Command-W. AppKit closes the window first and only then asks the app
/// whether it may quit, which is too late for a question in that window (task #275).
@MainActor
final class WindowCloser: NSObject {
    static let shared = WindowCloser()

    private weak var viewer: NSWindow?
    /// Whether the viewer has a question first. It asks it then.
    private var asks: () -> Bool = { false }

    /// SwiftUI may put its own button back, so this is called whenever the window's looks are checked.
    func adopt(_ window: NSWindow, asks: @escaping () -> Bool) {
        viewer = window
        self.asks = asks
        guard let button = window.standardWindowButton(.closeButton), button.target !== self else {
            return
        }
        button.target = self
        button.action = #selector(close(_:))
    }

    /// From the button, its window. From the menu, whichever is in front: Settings closes like this too.
    @objc func close(_ sender: Any?) {
        guard let window = (sender as? NSButton)?.window ?? NSApp.keyWindow else { return }
        guard window === viewer else { return window.performClose(sender) }
        // Not `performClose` here: it presses the close button, which ends up here again, and again, until Blaze crashes.
        // So this does what else it does: a window with a sheet stays, and its delegate has a say.
        if window.attachedSheet != nil || asks() { return }
        if window.delegate?.windowShouldClose?(window) == false { return }
        window.close()
    }
}
