import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class TranscriptTests: XCTestCase {
    private let paragraphs: [Transcript.Paragraph] = [
        .init(heading: "1 · Welcome", time: "0:00", text: "Welcome back. Today it's about ferries at night."),
        .init(heading: "", time: "0:21", text: "First, though, letters. There were a lot of them this week."),
        .init(
            heading: "2 · The Manual", time: "1:04",
            text: "The first thing we noticed was that nobody had really read the manual. It was still sealed. We opened it, "
                + "and half of it was about the lights, which nobody had asked about, and which didn't work either."),
        .init(heading: "", time: "1:52", text: "The other half took three weeks."),
    ]

    private func view(_ count: Int, height: CGFloat = 600) -> TranscriptScroll {
        let view = TranscriptScroll(frame: NSRect(x: 0, y: 0, width: 360, height: height))
        view.show(Transcript(version: 1, paragraphs: Array(paragraphs.prefix(count))))
        view.layoutSubtreeIfNeeded()
        return view
    }

    private func text(_ view: TranscriptScroll) -> NSTextView { view.documentView as! NSTextView }

    private func place(_ paragraph: Int, _ words: String) -> Transcript.Place {
        .init(paragraph: paragraph, range: (paragraphs[paragraph].text as NSString).range(of: words))
    }

    func testMoreTextLeavesTheRestAlone() {
        let view = view(2)
        let all = self.view(4)
        XCTAssertTrue(text(all).string.hasPrefix("1 · Welcome\n0:00\nWelcome back."))
        view.show(Transcript(version: 2, paragraphs: paragraphs))
        XCTAssertEqual(text(view).string, text(all).string)
        // The last one grows as more of it is heard.
        var shorter = paragraphs
        shorter[3].text = "The other half"
        view.show(Transcript(version: 3, paragraphs: shorter))
        view.show(Transcript(version: 4, paragraphs: paragraphs))
        XCTAssertEqual(text(view).string, text(all).string)
        XCTAssertEqual(text(view).textStorage, text(all).textStorage)
        view.show(Transcript(version: 5))
        XCTAssertEqual(text(view).string, "")
    }

    func testMarksAreOnTheirWords() {
        let view = view(4)
        let here = place(2, "It was still sealed.")
        view.mark(here: here, found: [place(2, "manual")], current: nil)
        let marked = { (words: String) in
            let all = self.text(view)
            let at = (all.string as NSString).range(of: words)
            return all.layoutManager?.temporaryAttribute(.backgroundColor, atCharacterIndex: at.location, effectiveRange: nil) as? NSColor
        }
        XCTAssertNotNil(marked("still sealed"))
        XCTAssertNotNil(marked("manual"))
        XCTAssertNil(marked("The first thing"))
        view.mark(here: place(3, "The other half took three weeks."), found: [], current: nil)
        XCTAssertNil(marked("still sealed"))
        XCTAssertNil(marked("manual"))
        XCTAssertNotNil(marked("three weeks"))
    }

    /// Somebody who reads elsewhere stays there when text comes in above.
    func testTextThatComesInAboveDoesntPushItAway() {
        let view = view(4, height: 90)
        view.follow(false)
        let top = { () -> String in
            let text = self.text(view)
            let y = view.contentView.bounds.minY - text.textContainerOrigin.y + 4
            let index = text.layoutManager!.characterIndex(
                for: NSPoint(x: 4, y: y), in: text.textContainer!, fractionOfDistanceBetweenInsertionPoints: nil)
            return String((text.string as NSString).substring(from: index).prefix(12))
        }
        let all = text(view)
        all.layoutManager!.ensureLayout(for: all.textContainer!)
        view.contentView.scroll(to: NSPoint(x: 0, y: 150))
        let before = top()
        XCTAssertFalse(before.hasPrefix("Welcome") || before.hasPrefix("1 "), before)
        let more = Transcript.Paragraph(heading: "", time: "0:09", text: String(repeating: "Something that was skipped. ", count: 12))
        view.show(Transcript(version: 2, paragraphs: [paragraphs[0], more] + paragraphs[1...]))
        XCTAssertEqual(top(), before)
    }

    /// Ten hours of an audiobook. A sentence is marked several times a second in the worst case, and a piece
    /// comes in every few seconds.
    func testABook() {
        let words = "It was a long way down to the harbour, and nobody had thought of bringing a light. "
        let long = (0..<1_800).map { i in
            Transcript.Paragraph(heading: i % 60 == 0 ? "\(i / 60 + 1) · A Chapter" : "", time: "0:00", text: String(repeating: words, count: 4))
        }
        let view = TranscriptScroll(frame: NSRect(x: 0, y: 0, width: 360, height: 700))
        let clock = ContinuousClock()
        let open = clock.measure {
            view.show(Transcript(version: 1, paragraphs: Array(long.dropLast())))
            view.mark(here: .init(paragraph: 1_500, range: NSRange(location: 0, length: 80)), found: [], current: nil)
        }
        let more = clock.measure { view.show(Transcript(version: 2, paragraphs: long)) }
        let step = clock.measure {
            view.mark(here: .init(paragraph: 1_500, range: NSRange(location: 84, length: 80)), found: [], current: nil)
        }
        let wider = clock.measure {
            view.setFrameSize(NSSize(width: 380, height: 700))
            view.layoutSubtreeIfNeeded()
        }
        print("BOOK open \(open) more \(more) step \(step) wider \(wider) height \(text(view).frame.height)")
        XCTAssertLessThan(step, .milliseconds(20))
    }

    func testSearching() {
        let places = [place(0, "Welcome"), place(2, "manual"), place(3, "half")]
        var search = TranscriptSearch(text: "x")
        XCTAssertEqual(search.count, "None")
        search.look(places)
        XCTAssertEqual(search.count, "1 of 3")
        search.step(-1)
        XCTAssertEqual(search.current, places[2])
        // One more was found before it since.
        search.look([places[0], place(1, "letters"), places[1], places[2]], stay: true)
        XCTAssertEqual(search.count, "4 of 4")
        search.step(1)
        XCTAssertEqual(search.count, "1 of 4")
    }

    /// `BLAZE_TRANSCRIPT=<folder>` leaves two pictures there.
    func testPicture() throws {
        guard let folder = ProcessInfo.processInfo.environment["BLAZE_TRANSCRIPT"] else { throw XCTSkip("no folder") }
        for look in [NSAppearance.Name.darkAqua, .aqua] {
            let view = view(4, height: 420)
            view.appearance = NSAppearance(named: look)
            view.mark(here: place(2, "It was still sealed."), found: [place(2, "the manual"), place(1, "letters")], current: place(1, "letters"))
            let bitmap = try XCTUnwrap(
                NSBitmapImageRep(
                    bitmapDataPlanes: nil, pixelsWide: 720, pixelsHigh: 840, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                    isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
            bitmap.size = view.bounds.size
            view.cacheDisplay(in: view.bounds, to: bitmap)
            let png = try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
            try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(look.rawValue).png"))
        }
    }
}
