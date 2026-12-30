import XCTest

@testable import BlazeViewerMac

final class AlbumChoiceTests: XCTestCase {
    /// The sheet says for how many photos it is, and a large number is written as the Mac writes one.
    func testTheSheetSaysHowManyPhotos() {
        let many = 12_000.formatted()
        XCTAssertNotEqual(many, "12000", "this Mac puts something between the thousands")
        XCTAssertEqual(CoreModel.albumSheetTitle(count: 1, key: ""), "Add to Album")
        XCTAssertEqual(CoreModel.albumSheetTitle(count: 12, key: ""), "Add 12 Photos to Album")
        XCTAssertEqual(CoreModel.albumSheetTitle(count: 12_000, key: ""), "Add \(many) Photos to Album")
        XCTAssertEqual(CoreModel.albumSheetTitle(count: 12_000, key: "3"), "Album for the Key")
        XCTAssertEqual(CoreModel.albumSheetNote(count: 12_000, key: ""), "")
        XCTAssertEqual(CoreModel.albumSheetNote(count: 1, key: "3"), "This photo is added now. From then on, 3 adds to that album.")
        XCTAssertEqual(CoreModel.albumSheetNote(count: 12_000, key: "3"), "\(many) photos are added now. From then on, 3 adds to that album.")
    }

    func testTypingFindsAnAlbumByItsNameAndItsFolders() {
        let rome = AlbumChoiceRow(id: "1", title: "Rome, été", inside: "Trips / Italy", key: "")
        for typed in ["", "rom", "ROME", "trips rome", "ital ete", "  rome  "] {
            XCTAssertTrue(rome.matches(typed), typed)
        }
        for typed in ["oslo", "rome oslo"] { XCTAssertFalse(rome.matches(typed), typed) }
    }

    private func row(_ id: String, _ title: String) -> AlbumChoiceRow {
        AlbumChoiceRow(id: id, title: title, inside: "", key: "")
    }

    /// Return once took the first album while another was highlighted.
    func testReturnTakesTheHighlightedAlbum() {
        var search = AlbumSearch([row("p", "Puffins"), row("o", "Oslo"), row("r", "Rome")])
        XCTAssertEqual(search.target, .album("p"), "not New Album, though that's above it")
        search.typed = "rom"
        XCTAssertEqual(search.target, .album("r"))
        search.typed = "o"
        XCTAssertEqual(search.target, .album("o"))
        search.move(1)
        XCTAssertEqual(search.target, .album("r"))
        search.move(5)
        XCTAssertEqual(search.target, .album("r"), "there's nothing after it")
        search.move(-1)
        search.move(-1)
        XCTAssertEqual(search.target, .new)
        search.move(-1)
        XCTAssertEqual(search.target, .new)
        search.move(1)
        XCTAssertEqual(search.target, .album("o"))
        search.move(1)
        search.typed = "os"
        XCTAssertEqual(search.target, .album("o"), "another search starts at its first album")
        search.typed = " summer "
        XCTAssertEqual(search.target, .new)
        search.move(1)
        XCTAssertEqual(search.target, .new)
        XCTAssertEqual(search.name, "summer")
    }

    func testANameThatIsTaken() {
        let albums = [row("p", "Puffins")]
        XCTAssertTrue(AlbumSearch.isTaken(" puffins ", by: albums))
        XCTAssertFalse(AlbumSearch.isTaken("Puffin", by: albums))
        XCTAssertFalse(AlbumSearch.isTaken("", by: albums))
    }
}
