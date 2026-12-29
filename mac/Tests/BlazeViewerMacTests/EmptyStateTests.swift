import AppKit
import SwiftUI
import XCTest

@testable import BlazeViewerMac

/// The buttons while nothing is open.
@MainActor
final class EmptyStateTests: XCTestCase {
    func testBrowseHasAButtonUntilItIsOpen() {
        XCTAssertEqual(EmptyStateView.buttons(browse: true, isOpen: false), [.file, .browse, .library])
        XCTAssertEqual(EmptyStateView.buttons(browse: true, isOpen: true), [.file, .library])
        XCTAssertEqual(EmptyStateView.buttons(browse: false, isOpen: false), [.file, .folder, .library], "without Browse as before")
    }

    /// For looking at it without a screen: BLAZE_BROWSE_SHOTS=a folder.
    func testPictures() throws {
        guard let to = ProcessInfo.processInfo.environment["BLAZE_BROWSE_SHOTS"] else { throw XCTSkip("only on request") }
        for dark in [true, false] {
            let view = NSHostingView(rootView: EmptyStateView(model: CoreModel()).background(dark ? Color.black : Color.white))
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 420, height: 340), styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = view
            RunLoop.main.run(until: Date().addingTimeInterval(0.2))
            view.layoutSubtreeIfNeeded()
            let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
            view.cacheDisplay(in: view.bounds, to: rep)
            let file = URL(fileURLWithPath: to).appending(path: "empty-\(dark ? "dark" : "light").png")
            try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: file)
        }
    }
}
