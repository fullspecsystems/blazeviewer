import AppKit
import XCTest

@testable import BlazeViewerMac

final class ScreenFitTests: XCTestCase {
    private let visible = NSRect(x: 0, y: 78, width: 1440, height: 656)
    private let screen = NSRect(x: 0, y: 0, width: 1440, height: 764)

    /// When the screens change, a window that's larger than the screen's visible part is fitted into it.
    func testAWindowLargerThanTheScreenIsFitted() {
        XCTAssertTrue(ScreenFit.isNeeded(for: screen, in: visible, state: .window))
        let tall = NSRect(x: 100, y: 0, width: 900, height: 800)
        XCTAssertTrue(ScreenFit.isNeeded(for: tall, in: visible, state: .window))
        XCTAssertFalse(ScreenFit.isNeeded(for: NSRect(x: 180, y: 104, width: 900, height: 600), in: visible, state: .window))
        XCTAssertFalse(ScreenFit.isNeeded(for: visible, in: visible, state: .window))
    }

    /// Blaze's own full screen goes along when a display comes, goes or changes its size. It stayed as large as the laptop's display, in the bottom left corner of the monitor.
    func testFullScreenFillsWhateverScreenItsOn() {
        let laptop = NSRect(x: 0, y: 0, width: 1470, height: 956)
        let monitor = NSRect(x: 0, y: 0, width: 2560, height: 1440)
        XCTAssertEqual(ScreenFit.filling(laptop, screen: monitor), monitor)
        XCTAssertEqual(ScreenFit.filling(monitor, screen: laptop), laptop)
        let beside = NSRect(x: 1470, y: -484, width: 2560, height: 1440)
        XCTAssertEqual(ScreenFit.filling(laptop.offsetBy(dx: 1470, dy: 0), screen: beside), beside)
        XCTAssertNil(ScreenFit.filling(monitor, screen: monitor), "nothing to do")
        XCTAssertNil(ScreenFit.filling(laptop, screen: nil), "between two displays there's none for a moment")
        XCTAssertNil(ScreenFit.filling(laptop, screen: .zero))
    }

    /// Not while the window fills the screen on purpose, in Blaze's F mode or in the Mac's own full screen (#344).
    /// And not on the way into F mode or out of it (#346): letting the menu bar and the Dock back is a change of the
    /// screen, the window is still as large as the screen at that moment, and the fit animated it into the visible
    /// part for 0.3 s before it got its own frame.
    func testAWindowThatFillsTheScreenOnPurposeIsLeftAlone() {
        for state in [ScreenFit.State.fMode, .macFullScreen, .switchingMode] {
            XCTAssertFalse(ScreenFit.isNeeded(for: screen, in: visible, state: state), "\(state)")
        }
    }
}
