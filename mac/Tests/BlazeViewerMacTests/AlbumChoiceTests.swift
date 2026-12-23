import XCTest

@testable import BlazeViewerMac

final class AlbumChoiceTests: XCTestCase {
    func testTypingFindsAnAlbumByItsNameAndItsFolders() {
        let rome = AlbumChoiceRow(id: "1", title: "Rome, été", inside: "Trips / Italy", key: "")
        for typed in ["", "rom", "ROME", "trips rome", "ital ete", "  rome  "] {
            XCTAssertTrue(rome.matches(typed), typed)
        }
        for typed in ["oslo", "rome oslo"] { XCTAssertFalse(rome.matches(typed), typed) }
    }
}
