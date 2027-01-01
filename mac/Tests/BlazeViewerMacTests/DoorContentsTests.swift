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
        XCTAssertEqual(DoorContents(["nothing", "1 GB", "Nothing Blaze can show", "0"])?.state, .nothing)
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

    /// A `FILE_ID.DIZ` of so many rows of 44 letters, as the core draws it: 8 points a letter and 16 a row.
    private func diz(_ rows: Int, columns: Int = 44) -> DoorDiz {
        DoorDiz(image: NSImage(size: NSSize(width: columns * 8, height: rows * 16)), text: "")
    }

    /// A DIZ never takes anything from the names and Open (task #173): in a window of any height they have the lines they have without one, and
    /// the card is no taller than the window lets it be. The DIZ has what's left, and all of it where there's room.
    func testADizLeavesTheNamesWhatTheyHad() {
        for count in [1, 3, 9, 220] {
            for height in stride(from: 150.0, through: 1400.0, by: 7.0) {
                let room = CGSize(width: 1200, height: height)
                let plain = DoorCardView.rooms(available: room, contents: made(count), diz: nil)
                let with = DoorCardView.rooms(available: room, contents: made(count), diz: diz(16))
                XCTAssertEqual(with.lines, plain.lines, "\(count) names in \(height)")
                XCTAssertEqual(plain.dizRows, 0)
                XCTAssertTrue(with.dizRows == 0 || with.dizRows >= DoorCardView.dizFewest, "\(with.dizRows) rows in \(height)")
                XCTAssertLessThanOrEqual(with.dizRows, 16)
                // Where the card fits at all, it still fits with its DIZ.
                if plain.height <= height { XCTAssertLessThanOrEqual(with.height, height, "\(count) names in \(height)") }
                XCTAssertEqual(with.width, with.dizRows > 0 ? 382 : 320)
            }
        }
        let tall = CGSize(width: 1200, height: 1400)
        XCTAssertEqual(DoorCardView.rooms(available: tall, contents: made(220), diz: diz(16)).dizRows, 16)
    }

    /// When room gets short, the DIZ gives way first: it loses rows from its end, and under four it's left out. A short one is shown whole or not.
    func testADizGivesWayFirst() {
        func rows(_ height: CGFloat, _ count: Int = 3, _ of: Int = 16, width: CGFloat = 1200) -> Int {
            DoorCardView.rooms(available: CGSize(width: width, height: height), contents: made(count), diz: diz(of)).dizRows
        }
        // Three names: all of it in a tall window, most of it in a small one, its first four rows in a smaller one, and then none. The head, the
        // names and Open take 262 points of the height, and the DIZ's own edges 25.
        XCTAssertEqual(rows(800), 16)
        XCTAssertEqual(rows(520), 14)
        XCTAssertEqual(rows(360), 4)
        XCTAssertEqual(rows(350), 0)
        // More names, fewer rows, and never the other way round.
        XCTAssertGreaterThan(rows(520, 3), rows(520, 9))
        var before = 0
        for height in stride(from: 200.0, through: 900.0, by: 4.0) {
            let now = rows(height)
            XCTAssertGreaterThanOrEqual(now, before, "a taller window never shows fewer rows (\(height))")
            before = now
        }
        // Two rows are two rows: shown when both fit, and not one of them.
        XCTAssertEqual(rows(800, 3, 2), 2)
        XCTAssertTrue([0, 2].contains(rows(330, 3, 2)))
        // It isn't made smaller: in a window narrower than it is, it's left out, and a narrow one stays in the card's own width.
        XCTAssertEqual(rows(800, width: 360), 0)
        XCTAssertEqual(rows(800, width: 382), 16)
        let narrow = DoorCardView.rooms(available: CGSize(width: 1200, height: 800), contents: made(3), diz: diz(5, columns: 30))
        XCTAssertEqual([CGFloat(narrow.dizRows), narrow.width], [5, 320])
    }
}
