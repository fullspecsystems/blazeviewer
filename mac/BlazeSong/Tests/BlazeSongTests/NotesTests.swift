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

    @MainActor
    func testItGoesWhenNobodyHasIt() {
        weak var gone: NoteRowsView?
        autoreleasepool {
            let view = NoteRowsView(frame: NSRect(x: 0, y: 0, width: 300, height: 5 * NoteLayout.row))
            view.arrange(cell: 13, gap: 3)
            view.show((0..<5).map { NoteRow(number: $0, text: "C-5 01v64 A04") })
            gone = view
        }
        XCTAssertNil(gone)
    }

    /// Quick Look's full screen is dark in a Mac that's light. The letters are drawn for the view's own look.
    @MainActor
    func testLettersFollowTheLookOfTheView() throws {
        for (look, bright) in [(NSAppearance.Name.darkAqua, true), (.aqua, false)] {
            // Whatever the Mac itself looks like, one of the two isn't it.
            let view = NoteRowsView(frame: NSRect(x: 0, y: 0, width: 300, height: NoteLayout.row))
            view.appearance = NSAppearance(named: look)
            view.arrange(cell: 13, gap: 3)
            view.show([NoteRow(number: 1, text: "C-5 01v64 A04")])
            let space = CGColorSpaceCreateDeviceRGB()
            let info = CGImageAlphaInfo.premultipliedLast.rawValue
            let context = try XCTUnwrap(
                CGContext(data: nil, width: 300, height: 21, bitsPerComponent: 8, bytesPerRow: 1200, space: space, bitmapInfo: info))
            let line = try XCTUnwrap(view.layer?.sublayers?.first { $0.contents != nil })
            line.render(in: context)
            let pixels = try XCTUnwrap(context.data).bindMemory(to: UInt8.self, capacity: 21 * 1200)
            // The note is the first thing after the number, and has the plain color of text.
            let from = Int(NoteLayout(channels: 1, cell: 13, gap: 3).x(ofChannel: 0))
            var inked = 0, light = 0
            for y in 0..<21 {
                for x in from..<(from + 24) where pixels[y * 1200 + x * 4 + 3] > 150 {
                    inked += 1
                    light += pixels[y * 1200 + x * 4] > 128 ? 1 : 0
                }
            }
            XCTAssertGreaterThan(inked, 10, look.rawValue)
            XCTAssertEqual(light * 2 > inked, bright, look.rawValue)
        }
    }

    func testAnOutlineFillsItsPlace() {
        let size = CGSize(width: 100, height: 40)
        let box = waveformOutline([1, 0, 0.5], at: CGPoint(x: 10, y: 20), size).boundingRect
        XCTAssertEqual(box, CGRect(x: 10, y: 0, width: 100, height: 40))
    }
}
