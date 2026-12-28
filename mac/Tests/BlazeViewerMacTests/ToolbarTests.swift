import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class ToolbarTests: XCTestCase {
    /// Blaze crashed on its first start when an item was made while the toolbar went on the window (`makeItems`).
    func testNoItemIsMadeWhileTheToolbarGoesOnTheWindow() throws {
        let controller = ToolbarController(model: nil)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 450), styleMask: [.titled],
            backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        controller.install(on: window)
        XCTAssertEqual(controller.madeLate, 0)
        let toolbar = try XCTUnwrap(window.toolbar)
        XCTAssertEqual(
            toolbar.items.map(\.itemIdentifier), controller.toolbarDefaultItemIdentifiers(toolbar))
        // The Customize sheet asks for copies, and they mustn't be the ones on the window.
        let fullscreen = try XCTUnwrap(toolbar.items.last)
        let copy = controller.toolbar(
            toolbar, itemForItemIdentifier: fullscreen.itemIdentifier, willBeInsertedIntoToolbar: false)
        XCTAssertNotNil(copy)
        XCTAssertFalse(copy === fullscreen)
    }
}
