import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class WindowCloserTests: XCTestCase {
    private func viewer() -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 600, height: 400),
            styleMask: [.titled, .closable], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        return window
    }

    private final class Closed: NSObject, NSWindowDelegate {
        var times = 0
        var may = true
        func windowShouldClose(_ sender: NSWindow) -> Bool { may }
        func windowWillClose(_ notification: Notification) { times += 1 }
    }

    /// Closing the viewer presses its close button, whose action closes the viewer: Blaze called itself until it crashed
    /// (0.10.0 and 0.11.0, on macOS 27.3.1).
    func testTheViewerClosesOnce() throws {
        for byButton in [true, false] {
            let (window, closed, closer) = (viewer(), Closed(), WindowCloser())
            window.delegate = closed
            var asked = 0
            var stays = true
            closer.adopt(window) {
                asked += 1
                return stays
            }
            let button = try XCTUnwrap(window.standardWindowButton(.closeButton))
            let close = { byButton ? button.performClick(nil) : closer.close(button) }
            close()
            XCTAssertEqual([asked, closed.times], [1, 0], "it has a question first")
            stays = false
            closed.may = false
            close()
            XCTAssertEqual([asked, closed.times], [2, 0], "its delegate says no")
            closed.may = true
            close()
            XCTAssertEqual([asked, closed.times], [3, 1])
        }
    }

    func testAnotherWindowIsntAskedAbout() throws {
        let (settings, closed, closer) = (viewer(), Closed(), WindowCloser())
        settings.delegate = closed
        closer.adopt(viewer()) {
            XCTFail("that's about the viewer")
            return true
        }
        closer.close(try XCTUnwrap(settings.standardWindowButton(.closeButton)))
        XCTAssertEqual(closed.times, 1)
    }
}
