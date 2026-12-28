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
        XCTAssertEqual(native.frameToPutBack(from: byDefault, screens: [screen]), before)
        XCTAssertNil(native.frameToPutBack(from: byDefault, screens: [screen]), "once, not at every later way out")
    }

    func testAWindowThatCameBackRightIsLeftAlone() {
        var native = NativeFullScreen()
        native.goesIn(from: before)
        XCTAssertNil(native.frameToPutBack(from: before, screens: [screen]))
    }

    /// The screen it was on may be gone by then. AppKit has found it a place, and that one is kept.
    func testAPlaceThatIsOnNoScreenAnyMoreIsNotPutBack() {
        var native = NativeFullScreen()
        native.goesIn(from: before.offsetBy(dx: 3000, dy: 0))
        XCTAssertNil(native.frameToPutBack(from: byDefault, screens: [screen]))
        native.goesIn(from: before.offsetBy(dx: 1220, dy: 0))
        XCTAssertNil(native.frameToPutBack(from: byDefault, screens: [screen]), "40 points of it aren't enough to grab")
        native.goesIn(from: before.offsetBy(dx: 1440, dy: 0))
        let second = screen.offsetBy(dx: 1440, dy: 0)
        XCTAssertEqual(
            native.frameToPutBack(from: byDefault, screens: [screen, second]), before.offsetBy(dx: 1440, dy: 0))
    }

    func testWithoutAWayInThereIsNothingToPutBack() {
        var native = NativeFullScreen()
        XCTAssertNil(native.frameToPutBack(from: byDefault, screens: [screen]))
    }

    /// AppKit may give up on the way in without telling us.
    func testAMoveThatNeverEndsIsForgotten() {
        let start = Date()
        var native = NativeFullScreen()
        native.beginsToMove(at: start)
        XCTAssertFalse(native.isOn([.titled], at: start.addingTimeInterval(NativeFullScreen.longest + 0.1)))
    }
}
