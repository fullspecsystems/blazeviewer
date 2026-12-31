import XCTest

@testable import BlazeViewerMac

/// The card of an archive with its contents (task #419): the words from the core, and how many of the names fit.
final class DoorContentsTests: XCTestCase {
    private func made(_ count: Int) -> DoorContents {
        let rows = (0..<min(count, 9)).flatMap { ["Photo", "\($0).jpg", "1 KB"] }
        return DoorContents(["known", "1.8 GB", "\(count) photos", "\(count)"] + rows)!
    }

    func testTheCoresWords() {
        XCTAssertNil(DoorContents([]))
        XCTAssertNil(DoorContents(["something", "", "", "0"]))
        let coming = DoorContents(["coming", "1 GB", "", "0"])!
        XCTAssertEqual(coming.state, .coming)
        XCTAssertTrue(coming.rows.isEmpty && coming.fit(lines: 9).more.isEmpty)
        let known = DoorContents(["known", "1 GB", "1 photo", "2", "Folder", "a", "1 item", "Other", "b.txt", ""])!
        XCTAssertEqual(known.rows.map(\.sign), [.folder, .other])
        XCTAssertEqual(known.rows[1].name, "b.txt")
        XCTAssertFalse(known.rows[1].sign.isShown)
        let note = DoorContents(["note", "1 GB", "", "0", "Why there are no names."])!
        XCTAssertEqual(note.note, "Why there are no names.")
        XCTAssertTrue(note.rows.isEmpty && known.note == nil)
        XCTAssertEqual(DoorContents(["nothing", "1 GB", "Nothing that Blaze can show", "0"])?.state, .nothing)
    }

    /// The same numbers as `archive_card::tests::many_names_are_counted`.
    func testManyNamesAreCounted() {
        func fit(_ count: Int, _ lines: Int) -> String {
            let (rows, more) = made(count).fit(lines: lines)
            return "\(rows.count) \(more)"
        }
        XCTAssertEqual(fit(1300, 9), "8 and 1,292 more")
        XCTAssertEqual(fit(9, 9), "9 ")
        XCTAssertEqual(fit(10, 9), "8 and 2 more")
        XCTAssertEqual(fit(9, 4), "3 and 6 more")
        XCTAssertEqual(fit(4, 4), "4 ")
        XCTAssertEqual(fit(9, 1), "0 9 items")
        XCTAssertEqual(fit(1300, 99), "8 and 1,292 more")
    }
}
