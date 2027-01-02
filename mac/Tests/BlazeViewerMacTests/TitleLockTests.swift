import AppKit
import XCTest

@testable import BlazeViewerMac

/// The viewer's title can't be hidden for a frame (task #463): after the quick full screen SwiftUI hid it with every
/// update of its own, and the toolbar was laid out without it until Blaze's next drain.
@MainActor
final class TitleLockTests: XCTestCase {
    private final class Bar: NSObject, NSToolbarDelegate {
        static let ids = ["one", "two", "three"].map { NSToolbarItem.Identifier($0) }
        func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { Self.ids }
        func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { Self.ids }
        func toolbar(
            _ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier, willBeInsertedIntoToolbar flag: Bool
        ) -> NSToolbarItem? {
            let item = NSToolbarItem(itemIdentifier: id)
            item.view = NSButton(title: id.rawValue, target: nil, action: nil)
            return item
        }
    }

    /// A window as the viewer's: a title, a subtitle, and a toolbar beside them.
    private func window(_ bar: Bar) -> NSWindow {
        autoreleasepool {
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 700, height: 300),
                styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: true)
            window.isReleasedWhenClosed = false
            window.title = "A name of some length.txt"
            window.subtitle = "Folder  ·  3 of 17"
            let toolbar = NSToolbar(identifier: "title-lock-test")
            toolbar.delegate = bar
            toolbar.displayMode = .iconOnly
            window.toolbar = toolbar
            window.toolbarStyle = .unified
            window.layoutIfNeeded()
            return window
        }
    }

    /// Where the first button is, across the window. `nil` if the toolbar hasn't put it anywhere.
    private func firstButton(_ window: NSWindow) -> CGFloat? {
        guard let view = window.toolbar?.items.first?.view, view.window === window else { return nil }
        return view.convert(view.bounds, to: nil).minX
    }

    /// As SwiftUI does it: hidden, from inside the window's layout, and then the layout goes on.
    private func hideAsSwiftUIWould(_ window: NSWindow) {
        window.titleVisibility = .hidden
        window.layoutIfNeeded()
    }

    func testAHiddenTitleIsShownAgainBeforeAnythingIsLaidOut() throws {
        let bar = Bar()
        let window = window(bar)
        let lock = TitleLock()
        lock.counts = true
        lock.adopt(window)
        let before = try XCTUnwrap(firstButton(window), "the toolbar never placed its buttons")

        hideAsSwiftUIWould(window)

        XCTAssertEqual(window.titleVisibility, .visible, "the title stayed hidden")
        XCTAssertEqual(firstButton(window), before, "the first button moved into the title's place")
        XCTAssertEqual(lock.caught, 1, "one hiding, one catch: nothing goes round in circles")

        // And what this is about: without the lock the same call moves the button, so the test can tell.
        let other = self.window(bar)
        let there = try XCTUnwrap(firstButton(other))
        hideAsSwiftUIWould(other)
        XCTAssertEqual(other.titleVisibility, .hidden)
        XCTAssertNotEqual(firstButton(other), there, "hiding the title moves nothing here, so this test proves nothing")
    }

    func testEveryTryIsCaughtAndNoneAnswered() {
        let bar = Bar()
        let window = window(bar)
        let lock = TitleLock()
        lock.counts = true
        lock.adopt(window)
        for _ in 0..<50 { hideAsSwiftUIWould(window) }
        XCTAssertEqual(window.titleVisibility, .visible)
        XCTAssertEqual(lock.caught, 50)
        // Showing it, and showing it again, is nothing to catch.
        window.titleVisibility = .visible
        XCTAssertEqual(lock.caught, 50)
    }

    func testInTheQuickFullScreenWithATitleBarItStaysHidden() {
        let bar = Bar()
        let window = window(bar)
        let lock = TitleLock()
        lock.counts = true
        lock.adopt(window)
        lock.mayHide = true
        window.titleVisibility = .hidden
        XCTAssertEqual(window.titleVisibility, .hidden)
        XCTAssertEqual(lock.caught, 0)
        // Back in a window, the next one who hides it is caught again.
        lock.mayHide = false
        window.titleVisibility = .visible
        hideAsSwiftUIWould(window)
        XCTAssertEqual(window.titleVisibility, .visible)
        XCTAssertEqual(lock.caught, 1)
    }

    /// A window that was hidden already when the lock came to it is put right at once.
    func testAWindowThatIsHiddenAlreadyIsPutRight() {
        let bar = Bar()
        let window = window(bar)
        window.titleVisibility = .hidden
        let lock = TitleLock()
        lock.adopt(window)
        XCTAssertEqual(window.titleVisibility, .visible)
    }

    /// A viewer that's closed may come back as another window. The new one is watched, the old one isn't any more, and
    /// the lock keeps neither of them alive.
    func testAnotherWindowTakesTheLockAndTheOldOneIsLetGo() {
        let bar = Bar()
        let lock = TitleLock()
        lock.counts = true
        weak var gone: NSWindow?
        autoreleasepool {
            let first = window(bar)
            gone = first
            lock.adopt(first)
            let second = window(bar)
            lock.adopt(second)
            hideAsSwiftUIWould(second)
            XCTAssertEqual(second.titleVisibility, .visible)
            first.titleVisibility = .hidden
            XCTAssertEqual(first.titleVisibility, .hidden, "the old window is still watched")
            XCTAssertEqual(lock.caught, 1)
            first.close()
            second.close()
        }
        XCTAssertNil(gone, "something keeps the closed window")
    }

    /// Blaze hides the title itself only where there's a title bar in the quick full screen. Without one nothing of it
    /// shows, and SwiftUI would repeat a hidden title for the rest of the sitting.
    func testBlazeHidesTheTitleOnlyWhereThereIsATitleBar() {
        XCTAssertFalse(TitleLock.wantsHidden(quickFullScreen: false, titled: true))
        XCTAssertFalse(TitleLock.wantsHidden(quickFullScreen: true, titled: false))
        XCTAssertTrue(TitleLock.wantsHidden(quickFullScreen: true, titled: true))
        XCTAssertFalse(TitleLock.wantsHidden(quickFullScreen: false, titled: false))
    }

    func testTheCounterSpeaksOnlyWhenItHasGrown() {
        let bar = Bar()
        let window = window(bar)
        let lock = TitleLock()
        lock.counts = false
        lock.adopt(window)
        hideAsSwiftUIWould(window)
        XCTAssertEqual(window.titleVisibility, .visible, "the lock holds without counting")
        XCTAssertEqual(lock.caught, 0, "nothing is counted in a normal run")
    }
}
