import AppKit
import BlazeMacFfi
import SwiftUI
import XCTest

@testable import BlazeViewerMac

@MainActor final class SourceSwitchTests: XCTestCase {
    func testOnlyAFileWithTwoSidesHasASwitch() {
        XCTAssertNil(SourceSide(shown: 0, picture: false))
        XCTAssertEqual(SourceSide(shown: 1, picture: true)?.source, true)
        XCTAssertEqual(SourceSide(shown: 2, picture: true)?.source, false)
    }

    /// Over a picture it would be in the way, so there only the pointer brings it. Everywhere else it has room of its own.
    func testItStaysOnlyWhereItCoversNothing() throws {
        let picture = try XCTUnwrap(SourceSide(shown: 2, picture: true))
        XCTAssertFalse(SourceSwitchLayer.stays(picture, text: false))
        let source = try XCTUnwrap(SourceSide(shown: 1, picture: true))
        XCTAssertTrue(SourceSwitchLayer.stays(source, text: false), "its text is on the way")
        let page = try XCTUnwrap(SourceSide(shown: 2, picture: false))
        XCTAssertTrue(SourceSwitchLayer.stays(page, text: true))
    }

    func testItGoesWhenThePointerLeavesOrRests() throws {
        let view = PointerNearView(frame: NSRect(x: 0, y: 0, width: 100, height: 100))
        var said: [Bool] = []
        view.change = { said.append($0) }
        XCTAssertNil(view.hitTest(NSPoint(x: 5, y: 5)), "clicks are for the picture")
        let event = try XCTUnwrap(NSEvent.mouseEvent(
            with: .mouseMoved, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil,
            eventNumber: 0, clickCount: 0, pressure: 0))
        view.mouseMoved(with: event)
        view.mouseMoved(with: event)
        XCTAssertEqual(said, [true])
        view.mouseExited(with: event)
        XCTAssertEqual(said, [true, false])
        view.mouseMoved(with: event)
        RunLoop.main.run(until: Date(timeIntervalSinceNow: PointerNearView.rest + 0.5))
        XCTAssertEqual(said, [true, false, true, false], "it rests")
    }

    /// `BLAZE_TEXT_SHOTS=FOLDER` draws it, over something light and something dark.
    func testDrawsTheSwitch() throws {
        guard let folder = ProcessInfo.processInfo.environment["BLAZE_TEXT_SHOTS"] else { throw XCTSkip("only for a look") }
        for dark in [false, true] {
            let sides = [(1, true), (2, true), (1, false), (2, false)].compactMap { SourceSide(shown: $0.0, picture: $0.1) }
            let all = VStack(spacing: 14) { ForEach(0..<4, id: \.self) { SourceSwitch(side: sides[$0]) {} } }
                .padding(20)
                .background(LinearGradient(colors: [.indigo, .orange], startPoint: .leading, endPoint: .trailing))
            let view = NSHostingView(rootView: all)
            view.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            view.frame = NSRect(origin: .zero, size: view.fittingSize)
            let window = NSWindow(contentRect: view.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = view
            view.layoutSubtreeIfNeeded()
            let image = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
            view.cacheDisplay(in: view.bounds, to: image)
            let png = try XCTUnwrap(image.representation(using: .png, properties: [:]))
            try png.write(to: URL(fileURLWithPath: folder).appending(path: "switch-\(dark ? "dark" : "light").png"))
        }
    }
}
