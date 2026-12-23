import AppKit

/// The viewer's close button and Command-W. AppKit closes the window first and only then asks the app
/// whether it may quit, which is too late for a question in that window (task #275).
@MainActor
final class WindowCloser: NSObject {
    static let shared = WindowCloser()

    private weak var viewer: NSWindow?
    private weak var model: CoreModel?

    /// SwiftUI may put its own button back, so this is called whenever the window's looks are checked.
    func adopt(_ window: NSWindow, model: CoreModel) {
        viewer = window
        self.model = model
        guard let button = window.standardWindowButton(.closeButton), button.target !== self else {
            return
        }
        button.target = self
        button.action = #selector(close(_:))
    }

    /// From the button, its window. From the menu, whichever is in front: Settings closes like this too.
    @objc func close(_ sender: Any?) {
        guard let window = (sender as? NSButton)?.window ?? NSApp.keyWindow else { return }
        if window === viewer, model?.asksAboutSelection() == true { return }
        window.performClose(sender)
    }
}
