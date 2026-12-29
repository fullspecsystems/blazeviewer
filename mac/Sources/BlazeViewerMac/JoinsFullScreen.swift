import AppKit
import SwiftUI

/// Lets the window it's in come up over a window that's in the Mac's own full screen, on that window's Space. Without
/// it macOS shows such a window on the desktop and switches there: Settings, opened from the viewer in full screen, took
/// the person away from their photo. Put it behind a window's content with `.background`.
struct JoinsFullScreen: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { Probe() }
    func updateNSView(_ nsView: NSView, context: Context) {}

    final class Probe: NSView {
        /// Before the view is in the window, so that the window knows it by the time it's shown.
        override func viewWillMove(toWindow newWindow: NSWindow?) {
            super.viewWillMove(toWindow: newWindow)
            guard let newWindow else { return }
            // One that goes full screen itself can't be another's companion. AppKit takes one or the other.
            guard newWindow.collectionBehavior.isDisjoint(with: [.fullScreenPrimary, .fullScreenNone]) else { return }
            newWindow.collectionBehavior.insert(.fullScreenAuxiliary)
        }
    }
}
