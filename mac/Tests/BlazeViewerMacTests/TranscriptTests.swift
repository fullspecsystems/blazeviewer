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
        XCTAssertTrue(text(all).string.hasPrefix("1 · Welcome\t0:00\nWelcome back."))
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

    private var talk: [Transcript.Paragraph] {
        var talk = paragraphs
        for (i, (voice, name)) in [(0, "Speaker 1"), (1, "Ada"), (0, "Speaker 1"), (1, "Ada")].enumerated() {
            talk[i].speaker = .init(voice: voice, color: voice, name: name, named: name == "Ada")
        }
        return talk
    }

    func testSpeakersAreOverTheirWords() throws {
        let view = view(4)
        view.show(Transcript(version: 2, paragraphs: talk))
        let all = text(view)
        XCTAssertTrue(all.string.hasPrefix("1 · Welcome\t0:00\nSpeaker 1\nWelcome back."))
        XCTAssertTrue(all.string.contains("at night.\nAda\t0:21\nFirst, though"))
        let color = { (words: String) in
            all.textStorage?.attribute(.foregroundColor, at: (all.string as NSString).range(of: words).location, effectiveRange: nil) as? NSColor
        }
        XCTAssertNotNil(color("Ada"))
        XCTAssertNotEqual(color("Ada"), color("Speaker 1"))
        XCTAssertEqual(color("First"), .labelColor)
        // The marks are still on their words.
        view.mark(here: place(1, "There were a lot of them this week."))
        let at = (all.string as NSString).range(of: "There were").location
        XCTAssertNotNil(all.layoutManager?.temporaryAttribute(.backgroundColor, atCharacterIndex: at, effectiveRange: nil))
        // A wider panel takes the times along, with and without a heading.
        view.setFrameSize(NSSize(width: 500, height: 600))
        for words in ["1 · Welcome", "Ada"] {
            let at = (all.string as NSString).range(of: words).location
            let style = all.textStorage?.attribute(.paragraphStyle, at: at, effectiveRange: nil) as? NSParagraphStyle
            XCTAssertGreaterThan(try XCTUnwrap(style?.tabStops.first?.location), 400, words)
        }
        // And without speakers it's as it was.
        view.show(Transcript(version: 3, paragraphs: paragraphs))
        XCTAssertEqual(all.string, text(self.view(4)).string)
    }

    /// The owner found a name that can be clicked too hard to discover (2026-12-26).
    func testAPencilSaysThatANameCanBeChanged() throws {
        let view = view(4)
        view.show(Transcript(version: 2, paragraphs: talk))
        let all = text(view)
        let window = NSWindow(contentRect: view.frame, styleMask: [.titled], backing: .buffered, defer: true)
        window.contentView = view
        all.layoutManager?.ensureLayout(for: all.textContainer!)
        let pencils = { view.pencils(in: all.bounds).map(\.0) }
        XCTAssertEqual(pencils(), [0, 2].compactMap(view.pencil), "only beside those who are a number")
        XCTAssertEqual(pencils().count, 2)
        // It's drawn there, and not beside Ada.
        let picture = try XCTUnwrap(all.bitmapImageRepForCachingDisplay(in: all.bounds))
        all.cacheDisplay(in: all.bounds, to: picture)
        let ink = { (place: NSRect) -> Bool in
            let scale = CGFloat(picture.pixelsWide) / all.bounds.width
            return stride(from: place.minX, to: place.maxX, by: 1).contains { x in
                stride(from: place.minY, to: place.maxY, by: 1).contains { y in
                    (picture.colorAt(x: Int(x * scale), y: Int(y * scale))?.alphaComponent ?? 0) > 0.3
                }
            }
        }
        XCTAssertTrue(ink(try XCTUnwrap(view.pencil(0))))
        XCTAssertFalse(ink(try XCTUnwrap(view.pencil(1))))
        // Until the pointer is there.
        let event = { (kind: NSEvent.EventType, place: NSRect) -> NSEvent in
            let at = all.convert(NSPoint(x: place.midX, y: place.midY), to: nil)
            return NSEvent.mouseEvent(
                with: kind, location: at, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                eventNumber: 0, clickCount: 1, pressure: 1)!
        }
        let ada = try XCTUnwrap(view.pencil(1))
        all.mouseMoved(with: event(.mouseMoved, ada.offsetBy(dx: -20, dy: 0)))
        XCTAssertEqual(pencils().count, 3)
        all.mouseMoved(with: event(.mouseMoved, ada.offsetBy(dx: 0, dy: 40)))
        XCTAssertEqual(pencils().count, 2)
        // A click on the pencil is one on the name.
        var gone = false
        view.clicked = { _, _ in gone = true }
        NSApplication.shared.postEvent(event(.leftMouseUp, ada), atStart: false)
        all.mouseDown(with: event(.leftMouseDown, ada))
        let field = all.subviews.compactMap { $0 as? NameField }.first
        XCTAssertEqual(field?.stringValue, "Ada")
        XCTAssertFalse(gone)
        field?.leave()
    }

    func testASpeakerGetsAName() throws {
        let view = view(4)
        view.show(Transcript(version: 2, paragraphs: talk))
        var (given, typing, gone): ([String], [Bool], [Int]) = ([], [], [])
        view.named = { given.append("\($0) \($1)") }
        view.naming = { typing.append($0) }
        view.clicked = { paragraph, _ in gone.append(paragraph) }
        let field = { self.text(view).subviews.compactMap { $0 as? NameField }.first }
        let press = { (key: Selector) in _ = field().map { $0.control($0, textView: NSTextView(), doCommandBy: key) } }
        view.rename(in: 1)
        XCTAssertEqual(field()?.stringValue, "Ada")
        field()?.stringValue = "Ben"
        // More text comes in meanwhile.
        var more = talk
        more[3].text += " And then some."
        view.show(Transcript(version: 3, paragraphs: more))
        XCTAssertEqual(field()?.stringValue, "Ben")
        press(#selector(NSResponder.insertNewline(_:)))
        XCTAssertNil(field())
        view.rename(in: 2)
        field()?.stringValue = "Nobody"
        press(#selector(NSResponder.cancelOperation(_:)))
        XCTAssertNil(field())
        // The text goes away under it.
        view.rename(in: 0)
        view.show(Transcript(version: 4))
        XCTAssertNil(field())
        XCTAssertEqual(given, ["1 Ben"])
        XCTAssertEqual(typing, [true, false, true, false, true, false])
        XCTAssertEqual(gone, [])
    }

    func testMarksAreOnTheirWords() {
        let view = view(4)
        view.mark(here: place(2, "It was still sealed."))
        let marked = { (words: String) in
            let all = self.text(view)
            let at = (all.string as NSString).range(of: words)
            return all.layoutManager?.temporaryAttribute(.backgroundColor, atCharacterIndex: at.location, effectiveRange: nil) as? NSColor
        }
        XCTAssertNotNil(marked("still sealed"))
        XCTAssertNil(marked("The first thing"))
        view.mark(here: place(3, "The other half took three weeks."))
        XCTAssertNil(marked("still sealed"))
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
            view.mark(here: .init(paragraph: 1_500, range: NSRange(location: 0, length: 80)))
        }
        let more = clock.measure { view.show(Transcript(version: 2, paragraphs: long)) }
        let step = clock.measure {
            view.mark(here: .init(paragraph: 1_500, range: NSRange(location: 84, length: 80)))
        }
        let wider = clock.measure {
            view.setFrameSize(NSSize(width: 380, height: 700))
            view.layoutSubtreeIfNeeded()
        }
        print("BOOK open \(open) more \(more) step \(step) wider \(wider) height \(text(view).frame.height)")
        XCTAssertLessThan(step, .milliseconds(20))
    }

    func testSearching() {
        let places = ["Welcome", "manual", "half"].map { TranscriptSearch.Place(time: "0:0\($0.count)", before: "the ", hit: $0) }
        var search = TranscriptSearch(text: "x")
        XCTAssertNil(search.number)
        search.look((3, places))
        XCTAssertEqual(search.number, "1 of 3")
        search.step(-1)
        XCTAssertEqual(search.at, 2)
        // One more was found before it since.
        search.look((4, [places[0], .init(time: "0:03", hit: "letters"), places[1], places[2]]), stay: true)
        XCTAssertEqual(search.number, "4 of 4")
        search.step(1)
        XCTAssertEqual(search.number, "1 of 4")
        // Only the first thousand are listed.
        search.look((60_213, places))
        // A large number is written as the Mac writes one: "60,213" here.
        let many = 60_213.formatted()
        XCTAssertNotEqual(many, "60213", "this Mac puts something between the thousands")
        XCTAssertEqual(search.number, "1 of \(many)")
        XCTAssertEqual(search.found, "\(many) places")
        search.look((1, [places[0]]))
        XCTAssertEqual(search.found, "1 place")
        search.look((0, []))
        XCTAssertEqual(search.found, "Not found")
    }

    func testSomebodyWhoScrollsAwayIsLeftAloneUntilTheyComeBack() {
        let view = view(4, height: 90)
        text(view).layoutManager!.ensureLayout(for: text(view).textContainer!)
        var follows: [Bool] = []
        view.followed = { follows.append($0) }
        let scrolled = { (y: CGFloat) in
            view.contentView.scroll(to: NSPoint(x: 0, y: y))
            NotificationCenter.default.post(name: NSScrollView.didLiveScrollNotification, object: view)
        }
        view.mark(here: place(0, "Welcome back."))
        scrolled(10)
        XCTAssertEqual(follows, [], "it's still in sight")
        scrolled(170)
        XCTAssertEqual(follows, [false])
        view.mark(here: place(0, "Today it's about ferries at night."))
        XCTAssertEqual(view.contentView.bounds.minY, 170)
        scrolled(20)
        XCTAssertEqual(follows, [false, true])
    }

    /// A chapter's time is at the right of its heading, also when a scroll bar comes in and takes room.
    func testTheTimeStaysBesideTheHeading() {
        let view = TranscriptScroll(frame: NSRect(x: 0, y: 0, width: 360, height: 150))
        (view.scrollerStyle, view.autohidesScrollers, view.hasVerticalScroller) = (.legacy, false, false)
        let line = { (words: String) -> CGFloat in
            let text = self.text(view)
            let layout = text.layoutManager!
            let glyph = layout.glyphIndexForCharacter(at: (text.string as NSString).range(of: words).location)
            return layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).minY
        }
        for count in 1...4 {
            view.show(Transcript(version: UInt64(count), paragraphs: Array(paragraphs.prefix(count))))
            text(view).layoutManager!.ensureLayout(for: text(view).textContainer!)
            view.hasVerticalScroller = count > 1
            view.tile()
            view.mark(here: place(count - 1, "The").range.location == NSNotFound ? place(0, "Welcome") : place(count - 1, "The"))
            XCTAssertEqual(line("1 · Welcome"), line("0:00"), "with \(count)")
            if count > 2 { XCTAssertEqual(line("2 · The Manual"), line("1:04"), "with \(count)") }
        }
        XCTAssertLessThan(text(view).frame.width, 350, "there's a scroll bar")
        view.setFrameSize(NSSize(width: 300, height: 150))
        view.layoutSubtreeIfNeeded()
        XCTAssertEqual(line("2 · The Manual"), line("1:04"))
    }

    func testLanguagesOfATag() async {
        XCTAssertEqual(SpeechLanguages.name(of: "fr"), "French")
        XCTAssertEqual(SpeechLanguages.name(of: "pt-BR"), "Portuguese (Brazil)")
        for tag in ["fr", "fr-CA"] { XCTAssertEqual(SpeechLanguages.code(of: tag), "fr", tag) }
        XCTAssertEqual(SpeechLanguages.code(of: ""), "")
    }

    /// Asking which languages there are downloads none.
    func testLanguagesOfThisMac() async throws {
        guard SpeechShim.isAvailable() else { throw XCTSkip("no speech engine on this Mac") }
        let speech = SpeechLanguages()
        await speech.load()
        print("LANGUAGES here: \(speech.list.filter(\.isHere).map(\.name)), others: \(speech.list.filter { !$0.isHere }.map(\.name))")
        XCTAssertGreaterThan(speech.list.count, 5)
        XCTAssertEqual(speech.list, SpeechLanguages.sorted(speech.list))
        let french = try XCTUnwrap(speech.language(for: "fr"))
        XCTAssertTrue(french.isHere || french.tag == "fr-FR", french.tag)
        XCTAssertNil(speech.language(for: "xx"))
        XCTAssertNil(speech.download)
    }

    /// `BLAZE_TRANSCRIPT=<folder>` leaves two pictures there.
    func testPicture() throws {
        guard let folder = ProcessInfo.processInfo.environment["BLAZE_TRANSCRIPT"] else { throw XCTSkip("no folder") }
        for look in [NSAppearance.Name.darkAqua, .aqua] {
            let view = view(4, height: 420)
            view.appearance = NSAppearance(named: look)
            view.mark(here: place(2, "It was still sealed."))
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
