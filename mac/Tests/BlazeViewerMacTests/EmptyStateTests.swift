import AppKit
import SwiftUI
import XCTest

@testable import BlazeViewerMac

/// The buttons while nothing is open.
@MainActor
final class EmptyStateTests: XCTestCase {
    func testBrowseHasAButtonThatGoesBothWays() {
        XCTAssertEqual(EmptyStateView.buttons(browse: true), [.file, .browse, .library])
        XCTAssertEqual(EmptyStateView.buttons(browse: false), [.file, .folder, .library], "without Browse as before")
        XCTAssertEqual(EmptyStateView.browseLabel(isOpen: false), "Browse Files")
        XCTAssertEqual(EmptyStateView.browseLabel(isOpen: true), "Hide Browser")
    }

    /// The key is the keymap's, so the button shows the one that somebody has chosen, and so do the menu and the toolbar.
    func testBrowseShowsItsKey() {
        let model = CoreModel()
        XCTAssertEqual(model.shortcut("browse"), "⌘\u{2009}B")
        XCTAssertTrue(model.toolbarTip("Browse", "browse").contains("⌘\u{2009}B"), model.toolbarTip("Browse", "browse"))
        XCTAssertEqual(BrowseModel.isOn, ProcessInfo.processInfo.environment["BLAZE_BROWSE"] != "0", "there unless it's turned off")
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
