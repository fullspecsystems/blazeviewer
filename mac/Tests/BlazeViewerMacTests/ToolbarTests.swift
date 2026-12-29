import AppKit
import BlazeMacFfi
import XCTest

@testable import BlazeViewerMac

@MainActor
final class ToolbarTests: XCTestCase {
    /// What the menus and the toolbar are told: everything off and nothing usable, but for what a test turns on.
    private func state(_ change: (inout MenuStateFfi) -> Void = { _ in }) -> MenuStateFfi {
        var s = MenuStateFfi(
            scale: 0, info_basic: false, info_full: false, panels_hidden: false, hide_panels_enabled: false,
            recursive: false, show_archives: false, show_audio: false, has_audio: false, play_folder: false,
            fullscreen: false, slideshow: false, mute_live_audio: false, subtitles: false,
            compare_pin_enabled: false, compare_pinned_here: false, compare_toggle_enabled: false,
            save_rotation_enabled: false, export_enabled: false, reveal_last_export_enabled: false,
            reveal_enabled: false, go_to_page_enabled: false, file_actions_enabled: false,
            cancel_scan_enabled: false, undo_enabled: false, undo_label: "".intoRustString(),
            space_toggles_video: false, export_mode: false, step_keys: 0, selected_count: 0,
            selected_here: false, selected_only: false, selected_files: false)
        change(&s)
        return s
    }

    /// A toolbar on a window, which doesn't remember what a test puts into it.
    private func installed() throws -> (ToolbarController, NSToolbar) {
        let controller = ToolbarController(model: nil)
        controller.toolbar.autosavesConfiguration = false
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 450), styleMask: [.titled],
            backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        controller.install(on: window)
        return (controller, try XCTUnwrap(window.toolbar))
    }

    /// "Show in Finder", put into the toolbar, stayed clickable with nothing open and answered "Nothing to reveal".
    /// The File menu greyed the same command out.
    func testShowInFinderIsGreyWithNothingToShow() throws {
        let (controller, toolbar) = try installed()
        toolbar.insertItem(withItemIdentifier: .reveal, at: 0)
        let reveal = try XCTUnwrap(toolbar.items.first { $0.itemIdentifier == .reveal })
        let sync = { (s: MenuStateFfi) in
            controller.sync(s, treeVisible: false, slideshowInterval: "4s", hasMotion: false, playing: false)
        }
        sync(state())
        XCTAssertFalse(reveal.isEnabled)
        sync(state { $0.reveal_enabled = true })
        XCTAssertTrue(reveal.isEnabled)
    }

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

    /// AppKit asks for a hidden toolbar's items only when somebody looks at them, which was too late for the finished ones.
    func testNorForAHiddenToolbar() throws {
        let saved = ["NSToolbar Configuration BlazeViewerToolbar": ["TB Is Shown": false]]
        let before = UserDefaults.standard.volatileDomain(forName: UserDefaults.argumentDomain)
        UserDefaults.standard.setVolatileDomain(
            before.merging(saved) { $1 }, forName: UserDefaults.argumentDomain)
        defer { UserDefaults.standard.setVolatileDomain(before, forName: UserDefaults.argumentDomain) }
        let controller = ToolbarController(model: nil)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 450), styleMask: [.titled],
            backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        controller.install(on: window)
        let toolbar = try XCTUnwrap(window.toolbar)
        XCTAssertFalse(toolbar.isVisible)
        XCTAssertEqual(toolbar.items.count, controller.toolbarDefaultItemIdentifiers(toolbar).count)
        XCTAssertEqual(controller.madeLate, 0)
    }
}
