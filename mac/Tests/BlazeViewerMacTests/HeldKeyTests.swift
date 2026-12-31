import AppKit
import XCTest

@testable import BlazeViewerMac

/// A key that's still down from before never answers a question (task #414): Return chooses the command in the menu bar, and held a moment longer it moved three files to the
/// Trash before anybody could read what was asked (Armin on Windows, Fabio on the Mac, 2026-12-31). Here a real question is up, on a window nobody sees.
@MainActor
final class HeldKeyTests: XCTestCase {
    func testAHeldKeyNeverReachesAQuestion() throws {
        _ = NSApplication.shared
        let model = CoreModel()
        let window = NSWindow(contentRect: NSRect(x: -9000, y: -9000, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        model.hostWindow = window
        defer { window.close() }
        let alert = NSAlert()
        alert.messageText = "Move them?"
        alert.addButton(withTitle: "Move")
        alert.addButton(withTitle: "Cancel")
        var answer: NSApplication.ModalResponse?
        func reaches(_ code: UInt16, _ text: String, again: Bool) throws -> Bool {
            let event = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: alert.window.windowNumber, context: nil, characters: text,
                charactersIgnoringModifiers: text, isARepeat: again, keyCode: code)
            return model.forward(try XCTUnwrap(event)) != nil
        }
        model.presentAlert(alert) { answer = $0 }
        XCTAssertNotNil(window.attachedSheet)
        for (code, text): (UInt16, String) in [(0x24, "\r"), (0x4C, "\u{3}"), (0x31, " ")] {
            XCTAssertFalse(try reaches(code, text, again: true), "held, \(code)")
            XCTAssertTrue(try reaches(code, text, again: false), "pressed anew, \(code)")
        }
        XCTAssertTrue(try reaches(0x35, "\u{1B}", again: true), "Esc only ever cancels")
        window.endSheet(alert.window, returnCode: .cancel)
        for _ in 0..<100 where answer == nil { RunLoop.current.run(until: Date().addingTimeInterval(0.02)) }
        XCTAssertEqual(answer, .cancel)
    }
}
