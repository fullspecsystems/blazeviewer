import XCTest

@testable import BlazeViewerMac

@MainActor
final class NavigationTipsTests: XCTestCase {
    func testOnlyDeleteOnItsOwnIsSpelledOut() {
        XCTAssertEqual(NavigationTipsView.keyName("\u{232b}"), "Delete")
        XCTAssertEqual(NavigationTipsView.keyName("Space"), "Space")
        XCTAssertEqual(NavigationTipsView.keyName("\u{2318}\u{2009}\u{232b}"), "\u{2318}\u{2009}\u{232b}")
        XCTAssertEqual(NavigationTipsView.keyName(""), "")
    }
}
