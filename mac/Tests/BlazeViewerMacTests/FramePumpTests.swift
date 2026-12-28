import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class FramePumpTests: XCTestCase {
    /// With Blaze hidden, Play Folder stopped after the song that was playing (0.11.0): the display has nothing to say to a
    /// window nobody sees, and Blaze waited for it.
    func testAHiddenWindowStillTicks() {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled],
            backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        let view = NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        window.contentView = view
        var ticks = 0
        let pump = FramePump(view: view) { ticks += 1 }
        let wait = { RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.6)) }
        wait()
        XCTAssertGreaterThanOrEqual(ticks, 4, "it's never been on screen")
        pump.paused = true
        ticks = 0
        wait()
        XCTAssertEqual(ticks, 0, "idle is idle")
        pump.paused = false
        wait()
        XCTAssertGreaterThanOrEqual(ticks, 4)
        pump.invalidate()
        ticks = 0
        wait()
        XCTAssertEqual(ticks, 0)
    }
}
