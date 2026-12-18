import AppKit
import PDFKit
import XCTest
@testable import BlazePDFText

final class PageTextTests: XCTestCase {
    func testClosingExportRestoresSelectionEvenWhenInspectorIsClosed() {
        var state = PageTextVisibility()
        XCTAssertEqual(state.update(covered: false, textTab: false), .none)
        XCTAssertEqual(state.update(covered: true, textTab: false), .refresh)
        XCTAssertEqual(state.update(covered: true, textTab: false), .none)
        XCTAssertEqual(state.update(covered: false, textTab: false), .refresh)
        XCTAssertEqual(state.update(covered: false, textTab: false), .none)
    }

    func testOnlyOpeningTextSkipsTheDelayWhilePaging() {
        var state = PageTextVisibility()
        XCTAssertEqual(state.update(covered: false, textTab: true), .immediate)
        XCTAssertEqual(state.update(covered: false, textTab: true), .none)
        XCTAssertEqual(state.update(covered: true, textTab: true), .refresh)
        XCTAssertEqual(state.update(covered: false, textTab: true), .immediate)
        XCTAssertEqual(state.update(covered: false, textTab: false), .none)
        XCTAssertEqual(state.update(covered: false, textTab: true), .immediate)
    }

    // Draw an actual two-page PDF with a nonzero crop origin. All test bytes stay in RAM.
    private func document(tall: Bool = false) throws -> PDFDocument {
        let bytes = NSMutableData()
        var box = CGRect(x: 0, y: 0, width: 300, height: tall ? 1200 : 400)
        let ctx = try XCTUnwrap(CGContext(consumer: CGDataConsumer(data: bytes)!, mediaBox: &box, nil))
        for words in ["", "Hello world"] {
            ctx.beginPDFPage(nil)
            let line = CTLineCreateWithAttributedString(NSAttributedString(
                string: words, attributes: [.font: NSFont.systemFont(ofSize: 18)]))
            ctx.textPosition = CGPoint(x: 60, y: 300)
            CTLineDraw(line, ctx)
            if tall && !words.isEmpty {
                ctx.textPosition = CGPoint(x: 110, y: 282)
                CTLineDraw(line, ctx)
            }
            ctx.endPDFPage()
        }
        ctx.closePDF()
        return try XCTUnwrap(PDFDocument(data: bytes as Data))
    }

    func testSelectOnlyTextOnTheDisplayedPageInEitherDirection() throws {
        let doc = try document()
        XCTAssertNil(PageText(document: doc, page: 0))
        XCTAssertNil(PageText(document: doc, page: 2))
        let layout = try XCTUnwrap(PageText(document: doc, page: 1))
        XCTAssertEqual(layout.text, "Hello world")
        let start = try XCTUnwrap(layout.hit(CGPoint(x: 65.0 / 300, y: 94.0 / 400)))
        XCTAssertNil(layout.hit(CGPoint(x: 0.05, y: 0.05)))
        XCTAssertEqual(layout.selection(start, 4), "Hello")
        XCTAssertEqual(layout.selection(4, start), "Hello")
        XCTAssertEqual(layout.selection(0, 10), "Hello world")
        XCTAssertEqual(layout.highlights(0, 4).count, 1)
        let view = PagePlacement(rect: CGRect(x: 0, y: 0, width: 300, height: 400), turns: 0)
        XCTAssertEqual(layout.nearest(CGPoint(x: 300, y: 100), in: view), 10)
    }

    func testPressNearTextFollowsScreenPointsAtEveryRotationAndScale() throws {
        let layout = try XCTUnwrap(PageText(document: document(), page: 1))
        let first = try XCTUnwrap(layout.highlights(0, 0).first)
        for turn in 0..<4 {
            for scale: CGFloat in [1, 2] {
                for zoom: CGFloat in [0.5, 2] {
                    let size = scale * zoom
                    let width = 300 * size, height = 400 * size
                    let rect = CGRect(x: -43, y: 29, width: turn % 2 == 0 ? width : height,
                                      height: turn % 2 == 0 ? height : width)
                    let view = PagePlacement(rect: rect, turns: turn)
                    func press(_ dx: CGFloat, _ dy: CGFloat) -> Int? {
                        let p = CGPoint(x: first.minX - dx * scale / width,
                                        y: first.minY - dy * scale / height)
                        return layout.hit(p.applying(view.transform), in: view, backingScale: scale)
                    }
                    XCTAssertEqual(press(7, 0), 0)
                    XCTAssertEqual(press(0, 7), 0)
                    XCTAssertNil(press(9, 0), "blank paper should pan")
                    XCTAssertNil(press(0, 9))
                    XCTAssertNil(press(6, 6), "use radial distance around the corner")
                }
            }
        }
    }

    func testPressPrefersExactHitsThenNearestLetterAcrossBandBoundaries() throws {
        let layout = try XCTUnwrap(PageText(document: document(), page: 1))
        let view = PagePlacement(rect: CGRect(x: 0, y: 0, width: 300, height: 400), turns: 0)
        let last = try XCTUnwrap(layout.highlights(10, 10).first).applying(view.transform)
        let exact = CGPoint(x: last.midX, y: last.midY)
        XCTAssertEqual(layout.hit(exact, in: view, backingScale: 1), 10)
        let above = CGPoint(x: last.midX, y: last.minY - 7)
        XCTAssertNil(layout.hit(view.pagePoint(above)))
        XCTAssertEqual(layout.hit(above, in: view, backingScale: 1), 10)
        let past = CGPoint(x: last.maxX + 20, y: last.midY)
        XCTAssertNil(layout.hit(past, in: view, backingScale: 1))
        XCTAssertEqual(layout.nearest(past, in: view), 10, "drag ends can stray farther")
    }

    func testDragKeepsThePressedLineInTheGapOnATallPage() throws {
        let layout = try XCTUnwrap(PageText(document: document(tall: true), page: 1))
        let last = try XCTUnwrap(layout.highlights(10, 10).first)
        let next = try XCTUnwrap(layout.highlights(11, layout.text.utf16.count - 1).last)
        // Four points from the end of the first line, six above the next one.
        let gap = CGPoint(x: last.maxX + 4.0 / 300, y: next.minY - 6.0 / 1200)
        XCTAssertTrue((last.minY...last.maxY).contains(gap.y))
        for turn in 0..<4 {
            let rect = CGRect(x: -60, y: 90, width: turn % 2 == 0 ? 300 : 1200,
                              height: turn % 2 == 0 ? 1200 : 300)
            let view = PagePlacement(rect: rect, turns: turn)
            let point = gap.applying(view.transform)
            XCTAssertEqual(layout.hit(point, in: view, backingScale: 1), 10)
            XCTAssertEqual(layout.nearest(point, in: view), 10)
        }
    }

    func testCroppedRotatedPageAndViewerRotationRoundTrip() throws {
        let doc = try document()
        let page = try XCTUnwrap(doc.page(at: 1))
        page.setBounds(CGRect(x: 30, y: 20, width: 250, height: 350), for: .cropBox)
        page.rotation = 90
        let layout = try XCTUnwrap(PageText(document: doc, page: 1))
        let first = CGPoint(x: 286.0 / 350, y: 35.0 / 250)
        XCTAssertEqual(layout.hit(first), 0)
        for turn in 0..<4 {
            let view = PagePlacement(rect: CGRect(x: -85, y: 42, width: 600, height: 500), turns: turn)
            let hit = view.pagePoint(first.applying(view.transform))
            XCTAssertEqual(hit.x, first.x, accuracy: 0.00001)
            XCTAssertEqual(hit.y, first.y, accuracy: 0.00001)
            XCTAssertEqual(layout.hit(hit), 0)
        }
    }
}
