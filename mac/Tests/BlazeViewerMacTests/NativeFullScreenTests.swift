import AppKit
import XCTest

@testable import BlazeViewerMac

final class NativeFullScreenTests: XCTestCase {
    func testItIsOnFromTheFirstMoveToTheLast() {
        let (window, full): (NSWindow.StyleMask, NSWindow.StyleMask) = ([.titled], [.titled, .fullScreen])
        let start = Date()
        var native = NativeFullScreen()
        XCTAssertFalse(native.isOn(window, at: start))
        native.beginsToMove(at: start)
        XCTAssertTrue(native.isOn(window, at: start), "the window grows before it says full screen")
        XCTAssertTrue(native.isMoving(at: start))
        native.hasMoved()
        XCTAssertTrue(native.isOn(full, at: start))
        XCTAssertFalse(native.isMoving(at: start))
        native.beginsToMove(at: start)
        XCTAssertTrue(native.isOn(window, at: start), "and it shrinks after that")
        native.hasMoved()
        XCTAssertFalse(native.isOn(window, at: start))
    }

    /// AppKit may give up on the way in without telling us.
    func testAMoveThatNeverEndsIsForgotten() {
        let start = Date()
        var native = NativeFullScreen()
        native.beginsToMove(at: start)
        XCTAssertFalse(native.isOn([.titled], at: start.addingTimeInterval(NativeFullScreen.longest + 0.1)))
    }
}
