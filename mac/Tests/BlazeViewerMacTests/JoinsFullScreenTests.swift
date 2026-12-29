import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class JoinsFullScreenTests: XCTestCase {
    /// Settings opened while the viewer is in the Mac's own full screen came up on the desktop, and the Mac switched
    /// there. A window that may join a full screen's Space comes up over the viewer.
    func testAWindowWithTheViewInItMayJoinAFullScreen() {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled, .closable],
            backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.collectionBehavior = [.participatesInCycle]
        XCTAssertFalse(window.collectionBehavior.contains(.fullScreenAuxiliary))
        window.contentView?.addSubview(JoinsFullScreen.Probe())
        XCTAssertTrue(window.collectionBehavior.contains(.fullScreenAuxiliary))
        XCTAssertTrue(window.collectionBehavior.contains(.participatesInCycle), "what it had, it keeps")
    }

    /// A window that can go full screen itself can't also be a companion: AppKit takes one or the other.
    func testAWindowThatGoesFullScreenItselfIsLeftAlone() {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled, .resizable],
            backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.collectionBehavior = [.fullScreenPrimary]
        window.contentView?.addSubview(JoinsFullScreen.Probe())
        XCTAssertEqual(window.collectionBehavior, [.fullScreenPrimary])
    }
}
