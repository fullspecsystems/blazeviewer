import XCTest

@testable import BlazeSong

final class NotesTests: XCTestCase {
    /// Four channels with everything, and the numbers that the core counts with.
    func testWhereTheLettersGo() {
        let layout = NoteLayout(channels: 4, cell: 13, gap: 3)
        let letters = (layout.width - 2 * NoteLayout.side) / NoteLayout.letter
        XCTAssertEqual(letters, 4 + 4 * 13 + 3 * 3, accuracy: 0.001)
        XCTAssertEqual(layout.x(ofChannel: 0), NoteLayout.side + 4 * NoteLayout.letter, accuracy: 0.001)
        XCTAssertEqual(layout.x(ofChannel: 3) - layout.x(ofChannel: 2), 16 * NoteLayout.letter, accuracy: 0.001)
        // The core takes 8 points for a letter and leaves 48 beside them. That has to do, in any window.
        for width in stride(from: 300.0, through: 3000, by: 10) {
            let letters = ((width - 48) / 8).rounded(.down)
            XCTAssertLessThanOrEqual(letters * NoteLayout.letter + 2 * NoteLayout.side, width)
        }
    }

    @MainActor
    func testARowIsDrawnOnceAndMoves() {
        let view = NoteRowsView(frame: NSRect(x: 0, y: 0, width: 300, height: 5 * NoteLayout.row))
        view.arrange(cell: 13, gap: 3)
        let rows = (0..<9).map { NoteRow(number: $0, text: "C-5 01v64 A0\($0)") }
        view.show(Array(rows[0..<5]))
        let before = Set((view.layer?.sublayers ?? []).map(ObjectIdentifier.init))
        XCTAssertEqual(before.count, 6, "and the frame around the one that's heard")
        view.show(Array(rows[1..<6]))
        let after = Set((view.layer?.sublayers ?? []).map(ObjectIdentifier.init))
        XCTAssertEqual(before.intersection(after).count, 5)
        XCTAssertEqual(after.count, 6)
    }

    func testAnOutlineFillsItsPlace() {
        let size = CGSize(width: 100, height: 40)
        let box = waveformOutline([1, 0, 0.5], at: CGPoint(x: 10, y: 20), size).boundingRect
        XCTAssertEqual(box, CGRect(x: 10, y: 0, width: 100, height: 40))
    }
}
