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

    private let screen = NSRect(x: 0, y: 0, width: 1440, height: 764)
    private let before = NSRect(x: 180, y: 104, width: 900, height: 600)
    /// SwiftUI's own size for a new window, in the middle of the screen.
    private let byDefault = NSRect(x: 270, y: 181, width: 900, height: 450)

    /// AppKit brings a window back from full screen to where the person last put it by hand. A frame Blaze set itself,
    /// like the remembered one at the start, doesn't count for it, so the window came back at SwiftUI's own size and
    /// that was remembered (#344).
    func testTheWindowGoesBackToWhereItWas() {
        var native = NativeFullScreen()
        native.goesIn(from: before)
        native.goesOut(on: screen)
        XCTAssertEqual(native.frameToPutBack(from: byDefault), before)
        XCTAssertNil(native.frameToPutBack(from: byDefault), "once, not at every later way out")
    }

    func testAWindowThatCameBackRightIsLeftAlone() {
        var native = NativeFullScreen()
        native.goesIn(from: before)
        native.goesOut(on: screen)
        XCTAssertNil(native.frameToPutBack(from: before))
    }

    /// Somebody may have moved the full screen to another display in Mission Control and left it there. The old place
    /// is still on a screen, but the window isn't pulled back to the first display: AppKit has found it a place on
    /// the one it's on.
    func testAWindowThatLeavesFullScreenOnAnotherDisplayStaysThere() {
        let second = screen.offsetBy(dx: 1440, dy: 0)
        var native = NativeFullScreen()
        native.goesIn(from: before)
        native.goesOut(on: second)
        XCTAssertNil(native.frameToPutBack(from: byDefault.offsetBy(dx: 1440, dy: 0)))
        native.goesIn(from: before.offsetBy(dx: 1440, dy: 0))
        native.goesOut(on: second)
        XCTAssertEqual(
            native.frameToPutBack(from: byDefault.offsetBy(dx: 1440, dy: 0)), before.offsetBy(dx: 1440, dy: 0),
            "and one that was on the second display goes back to its place there")
    }

    /// The screen it was on may be gone or smaller by then, so that too little of the old place is left to grab.
    func testAPlaceThatIsHardlyOnTheScreenIsNotPutBack() {
        var native = NativeFullScreen()
        native.goesIn(from: before.offsetBy(dx: 3000, dy: 0))
        native.goesOut(on: screen)
        XCTAssertNil(native.frameToPutBack(from: byDefault))
        native.goesIn(from: before.offsetBy(dx: 1220, dy: 0))
        native.goesOut(on: screen)
        XCTAssertNil(native.frameToPutBack(from: byDefault), "40 points of it aren't enough to grab")
    }

    func testWithoutAWayInOrOutThereIsNothingToPutBack() {
        var native = NativeFullScreen()
        XCTAssertNil(native.frameToPutBack(from: byDefault))
        native.goesIn(from: before)
        XCTAssertNil(native.frameToPutBack(from: byDefault), "the way out was never announced")
        native.goesOut(on: screen)
        XCTAssertNil(native.frameToPutBack(from: byDefault), "and the way in was used up")
    }

    /// AppKit may give up on the way in without telling us.
    func testAMoveThatNeverEndsIsForgotten() {
        let start = Date()
        var native = NativeFullScreen()
        native.beginsToMove(at: start)
        XCTAssertFalse(native.isOn([.titled], at: start.addingTimeInterval(NativeFullScreen.longest + 0.1)))
    }
}
