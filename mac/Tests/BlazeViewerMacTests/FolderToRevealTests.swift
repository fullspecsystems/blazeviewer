import XCTest

@testable import BlazeViewerMac

/// The folder list scrolls to the folder of the photo on screen (task #311).
final class FolderToRevealTests: XCTestCase {
    private func rows(_ places: [(String, Int?)]) -> [Int?] {
        var folder = FolderToReveal()
        return places.map { folder.row(for: .init(path: $0.0, row: $0.1)) }
    }

    /// The panel was opened with 400 folders, and it stayed at the top.
    func testARowThatComesLaterThanItsPath() {
        XCTAssertEqual(rows([("/a/f390", nil), ("/a/f390", nil), ("/a/f390", 391)]), [nil, nil, 391])
    }

    func testEachFolderOnce() {
        XCTAssertEqual(rows([("/a/b", 2), ("/a/c", 3), ("/a/b", 2)]), [2, 3, 2])
    }

    /// Opening a folder above it moves its row, and the list has to stay where somebody scrolled it.
    func testARowThatMovesIsLeftAlone() {
        XCTAssertEqual(rows([("/a/b", 2), ("/a/b", 12), ("/a/b", nil), ("/a/b", 2)]), [2, nil, nil, nil])
    }

    /// Going on before the first one's row was there.
    func testOnlyTheLatestFolder() {
        XCTAssertEqual(rows([("/a/b", nil), ("/a/c", nil), ("/a/c", 7)]), [nil, nil, 7])
    }
}
