import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class ShortcutCaptureTests: XCTestCase {
    private func window() -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered,
            defer: true)
        window.isReleasedWhenClosed = false
        return window
    }

    /// With a shortcut waiting for its key in Settings, an archive opened from Finder asked for its password in the
    /// viewer. The first letter of the password became the shortcut, written to the keymap file, and the field stayed a
    /// letter short. The editor's monitor sees every key the app gets, so it takes only one pressed in its own window.
    func testOnlyAKeyPressedInSettingsBecomesAShortcut() {
        let settings = window()
        let passwordSheet = window()
        XCTAssertTrue(ShortcutsPane.takes(keyIn: settings, armedIn: settings))
        XCTAssertFalse(ShortcutsPane.takes(keyIn: passwordSheet, armedIn: settings), "a password being typed")
        XCTAssertFalse(ShortcutsPane.takes(keyIn: nil, armedIn: settings), "a key that belongs to no window")
        XCTAssertFalse(ShortcutsPane.takes(keyIn: settings, armedIn: nil), "the window it was armed in is gone")
        XCTAssertFalse(ShortcutsPane.takes(keyIn: nil, armedIn: nil))
    }
}
