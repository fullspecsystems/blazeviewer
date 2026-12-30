import XCTest

@testable import BlazeViewerMac

/// Nothing here runs the script: it would empty the Trash of whoever runs the tests.
final class FinderTrashTests: XCTestCase {
    func testWhatCameOfIt() {
        XCTAssertEqual(FinderTrash.outcome(status: 0, said: ""), .emptied)
        XCTAssertEqual(FinderTrash.outcome(status: 1, said: "execution error: User canceled. (-128)"), .cancelled)
        guard case .failed(let refused) = FinderTrash.outcome(status: 1, said: "Not authorized to send Apple events to Finder. (-1743)") else {
            return XCTFail("refused")
        }
        XCTAssertTrue(refused.contains("Automation"))
        XCTAssertEqual(FinderTrash.outcome(status: 1, said: "something else (-1712)"), .failed("Couldn’t empty the Trash"))
    }
}
