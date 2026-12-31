import AppKit
import XCTest

@testable import BlazeViewerMac

/// A key that's still down from before never answers a question (task #414). The presses go through the application's own queue to a real sheet: the rule by itself was right
/// all along, and three files still went to the Trash (Fabio, 2026-12-31).
@MainActor
final class HeldKeyTests: XCTestCase {
    private var window: NSWindow!
    private var alert: NSAlert!
    private var answer: NSApplication.ModalResponse?

    private func ask() -> CoreModel {
        _ = NSApplication.shared
        let model = CoreModel()
        window = NSWindow(contentRect: NSRect(x: -9000, y: -9000, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        model.hostWindow = window
        alert = NSAlert()
        alert.messageText = "Move them?"
        alert.addButton(withTitle: "Move")
        alert.addButton(withTitle: "Cancel")
        model.presentAlert(alert) { self.answer = $0 }
        run(0.3)
        XCTAssertNotNil(window.attachedSheet)
        return model
    }

    override func tearDown() { MainActor.assumeIsolated { window?.close() } }

    /// What's in the queue goes where the application sends it. `press`: AppKit's own way to the button, whoever else has had the event.
    private func run(_ seconds: TimeInterval, pressing button: Int? = nil) {
        let end = Date().addingTimeInterval(seconds)
        while Date() < end {
            guard let event = NSApp.nextEvent(matching: .any, until: Date().addingTimeInterval(0.01), inMode: .default, dequeue: true) else { continue }
            if event.type == .keyDown, let button { alert.buttons[button].performClick(nil) } else { NSApp.sendEvent(event) }
        }
    }

    private func post(_ code: UInt16, _ text: String, again: Bool) {
        let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: alert.window.windowNumber, context: nil,
            characters: text, charactersIgnoringModifiers: text, isARepeat: again, keyCode: code)
        NSApp.postEvent(event!, atStart: false)
    }

    func testAButtonIgnoresAHeldKey() {
        for (code, text): (UInt16, String) in [(0x24, "\r"), (0x4C, "\u{3}"), (0x31, " ")] {
            answer = nil
            let model = ask()
            for _ in 0..<10 { post(code, text, again: true) }
            run(0.4, pressing: 0)
            XCTAssertNil(answer, "held, \(code)")
            XCTAssertNotNil(window.attachedSheet)
            post(code, text, again: false)
            run(0.6, pressing: 0)
            XCTAssertEqual(answer, .alertFirstButtonReturn, "pressed anew, \(code)")
            window.close()
            withExtendedLifetime(model) {}
        }
    }

    /// The other button, and a click, which has no key press with it at all.
    func testAClickAnswersAsAlways() {
        let model = ask()
        alert.buttons[1].performClick(nil)
        run(0.6)
        XCTAssertEqual(answer, .alertSecondButtonReturn)
        withExtendedLifetime(model) {}
    }

    /// And the application itself drops them before they get there.
    func testTheMonitorDropsAHeldKey() {
        var passed = 0
        let model = ask()
        for again in [true, false] {
            for _ in 0..<10 {
                let event = NSEvent.keyEvent(
                    with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: alert.window.windowNumber, context: nil, characters: "\r",
                    charactersIgnoringModifiers: "\r", isARepeat: again, keyCode: 0x24)!
                passed += model.forward(event) == nil ? 0 : 1
            }
            XCTAssertEqual(passed, again ? 0 : 10)
        }
    }
}
