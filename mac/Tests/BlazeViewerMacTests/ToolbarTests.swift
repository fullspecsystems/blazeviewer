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
            recursive: false, show_archives: false, show_audio: false, viewed: 0, code_by_folder: false, has_audio: false, play_folder: false,
            fullscreen: false, slideshow: false, mute_live_audio: false, subtitles: false,
            compare_pin_enabled: false, compare_pinned_here: false, compare_toggle_enabled: false,
            save_rotation_enabled: false, export_enabled: false, reveal_last_export_enabled: false,
            reveal_enabled: false, go_to_page_enabled: false, file_actions_enabled: false,
            cancel_scan_enabled: false, undo_enabled: false, undo_label: "".intoRustString(), trashed: "".intoRustString(),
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

    /// Browse ends in the gap after its button, so the toolbar has to say where that is: as far from the right edge in every window that has room for all buttons.
    func testTheToolbarKnowsTheGapAfterBrowse() throws {
        var gaps: [CGFloat] = []
        for width in [1100, 1400] as [CGFloat] {
            let controller = ToolbarController(model: nil)
            controller.toolbar.autosavesConfiguration = false
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: width, height: 450), styleMask: [.titled, .resizable],
                backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            controller.install(on: window)
            window.layoutIfNeeded()
            guard case .at(let gap) = controller.gapAfterBrowse() else { return XCTFail("\(width): \(controller.gapAfterBrowse())") }
            XCTAssertGreaterThan(gap, 300)
            XCTAssertLessThan(gap, width)
            gaps.append(gap)
        }
        XCTAssertEqual(gaps[0], gaps[1], accuracy: 1, "\(gaps)")
    }

    /// While something is dragged, macOS lays the toolbar out without the title now and then. The gap isn't where it was for those few frames, and it isn't gone either.
    func testAToolbarWithoutItsTitleSaysNothingAboutTheGap() {
        typealias T = ToolbarController
        // In points, from the owner's recording: with the title, and a frame later without it.
        XCTAssertEqual(T.gap(from: 317, to: 326, in: 955, afterTitle: true), .at(633.5))
        XCTAssertEqual(T.gap(from: 135, to: 235, in: 955, afterTitle: true), .unknown)
        XCTAssertEqual(T.gap(from: 517, to: 700, in: 955, afterTitle: false), .none, "somebody has put a space there, among the buttons")
        XCTAssertEqual(T.gap(from: 326, to: 317, in: 955, afterTitle: true), .at(633.5), "a little over each other")
        XCTAssertEqual(T.gap(from: 400, to: 300, in: 955, afterTitle: true), .none)
    }

    /// Somebody takes Browse's button out of the toolbar, or puts it at the end: there's no gap to go by any more, and Browse hears of it.
    func testACustomizedToolbarMayHaveNoGap() throws {
        let controller = ToolbarController(model: nil)
        controller.toolbar.autosavesConfiguration = false
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1200, height: 450), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        controller.install(on: window)
        let toolbar = try XCTUnwrap(window.toolbar)
        func gap() -> ToolbarController.Gap {
            window.layoutIfNeeded()
            return controller.gapAfterBrowse()
        }
        func isThere() -> Bool { if case .at = gap() { true } else { false } }
        XCTAssertTrue(isThere())
        var heard = 0
        controller.itemsChanged = { heard += 1 }
        toolbar.removeItem(at: try XCTUnwrap(toolbar.items.firstIndex { $0.itemIdentifier == .browse }))
        XCTAssertEqual(gap(), .none)
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        XCTAssertEqual(heard, 1, "also when one goes")
        toolbar.insertItem(withItemIdentifier: .browse, at: toolbar.items.count)
        XCTAssertEqual(gap(), .none, "nothing comes after it")
        toolbar.insertItem(withItemIdentifier: .flexibleSpace, at: toolbar.items.count)
        XCTAssertEqual(gap(), .none, "a space is no button")
        toolbar.removeItem(at: try XCTUnwrap(toolbar.items.firstIndex { $0.itemIdentifier == .browse }))
        // Between other buttons there's a gap too, or it's known that there's none to go by: never the old one (Fabio, 2026-12-31).
        for before in [NSToolbarItem.Identifier.random, .folderNav, .slideshow] {
            toolbar.insertItem(withItemIdentifier: .browse, at: try XCTUnwrap(toolbar.items.firstIndex { $0.itemIdentifier == before }))
            XCTAssertNotEqual(gap(), .unknown, before.rawValue)
            toolbar.removeItem(at: try XCTUnwrap(toolbar.items.firstIndex { $0.itemIdentifier == .browse }))
        }
        toolbar.insertItem(withItemIdentifier: .browse, at: 0)
        XCTAssertTrue(isThere())
        toolbar.isVisible = false
        XCTAssertEqual(gap(), .unknown, "hidden, it stays as it was")
    }

    /// In a narrow window, items move into the toolbar's » menu. Previous and Next, and the two Random buttons, are
    /// views that take the mouse themselves, and a view can't go into a menu: they were there under their names,
    /// "Navigate" and "Random", and choosing them did nothing. Now each opens its two commands, named as in the Go menu.
    func testNavigateAndRandomWorkFromTheOverflowMenu() throws {
        let (controller, toolbar) = try installed()
        let expected: [(NSToolbarItem.Identifier, [String], [String])] = [
            (.navigation, ["Previous", "Next"], ["prev", "next"]),
            (.random, ["Previous Random", "Random"], ["random_prev", "random"]),
        ]
        for (id, titles, actions) in expected {
            let item = try XCTUnwrap(toolbar.items.first { $0.itemIdentifier == id })
            let entries = try XCTUnwrap(item.menuFormRepresentation?.submenu?.items, id.rawValue)
            XCTAssertEqual(entries.map(\.title), titles)
            XCTAssertEqual(entries.compactMap { $0.representedObject as? String }, actions)
            for entry in entries {
                XCTAssertNotNil(entry.action)
                XCTAssertTrue(entry.target === controller)
            }
        }
    }

    /// What a screen reader calls the six buttons for moving on: a segment takes its name from its image, and these had none ("Forward" for
    /// Next Photo, as Browse's own Forward is called, and nothing at all for the two Random and the two Folder buttons).
    func testTheButtonsForMovingOnHaveNames() throws {
        let (_, toolbar) = try installed()
        let item = { (id: NSToolbarItem.Identifier) in try XCTUnwrap(toolbar.items.first { $0.itemIdentifier == id }, id.rawValue) }
        for (id, names) in [(NSToolbarItem.Identifier.navigation, ["Previous Photo", "Next Photo"]), (.random, ["Previous Random", "Random"])] {
            let segments = try XCTUnwrap(try item(id).view as? NSSegmentedControl, id.rawValue)
            XCTAssertEqual((0..<segments.segmentCount).map { segments.image(forSegment: $0)?.accessibilityDescription }, names)
            // And as the system asks: the segments are the cell's children.
            let said = (segments.cell?.accessibilityChildren() ?? []).compactMap { ($0 as? NSAccessibilityProtocol)?.accessibilityLabel() }
            XCTAssertEqual(said, names, id.rawValue)
        }
        let folders = try XCTUnwrap(try item(.folderNav) as? NSToolbarItemGroup)
        XCTAssertEqual(folders.subitems.map { $0.image?.accessibilityDescription }, ["Previous Folder", "Next Folder"])
    }

    /// An item put into the toolbar comes as it was made: Slideshow says "4s" whatever the interval is, and Play
    /// Animation looks ready on a still. They stayed so until something else changed. The toolbar now asks to be told
    /// the state again a moment after an item was added, when the item is among its items.
    func testAnItemPutIntoTheToolbarIsToldTheStateAtOnce() throws {
        let (controller, toolbar) = try installed()
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        var asked = 0
        controller.itemsChanged = { [unowned controller] in
            asked += 1
            controller.sync(
                self.state(), treeVisible: false, slideshowInterval: "10s", hasMotion: false, playing: false)
        }
        let at = try XCTUnwrap(toolbar.items.firstIndex { $0.itemIdentifier == .slideshow })
        toolbar.removeItem(at: at)
        toolbar.insertItem(withItemIdentifier: .slideshow, at: at)
        toolbar.insertItem(withItemIdentifier: .reveal, at: 0)
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        XCTAssertEqual(asked, 1, "once for however many came together")
        let slideshow = try XCTUnwrap(toolbar.items.first { $0.itemIdentifier == .slideshow })
        XCTAssertEqual((slideshow.view as? NSButton)?.title, "  10s")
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

    /// Somebody has arranged their toolbar before there was a button for Browse. After the update it's there, and it was made in time.
    func testANewButtonComesToAToolbarSomebodyHasArranged() throws {
        guard BrowseModel.isOn else { throw XCTSkip("there's no Browse") }
        let controller = ToolbarController(model: nil)
        let old = controller.toolbarDefaultItemIdentifiers(controller.toolbar).filter { $0 != .browse }.map(\.rawValue)
        let theirs = Array(old.dropLast(2))
        let saved: [String: Any] = [
            "TB Is Shown": true, "TB Default Item Identifiers": old, "TB Item Identifiers": theirs,
        ]
        let before = UserDefaults.standard.volatileDomain(forName: UserDefaults.argumentDomain)
        UserDefaults.standard.setVolatileDomain(
            before.merging(["NSToolbar Configuration BlazeViewerToolbar": saved]) { $1 }, forName: UserDefaults.argumentDomain)
        defer {
            UserDefaults.standard.setVolatileDomain(before, forName: UserDefaults.argumentDomain)
            // AppKit has written down what the toolbar became, for the test runner and not for Blaze.
            UserDefaults.standard.removeObject(forKey: "NSToolbar Configuration BlazeViewerToolbar")
        }
        let updated = ToolbarController(model: nil)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 900, height: 450), styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        updated.install(on: window)
        XCTAssertEqual(window.toolbar?.items.map(\.itemIdentifier.rawValue), [NSToolbarItem.Identifier.browse.rawValue] + theirs)
        XCTAssertEqual(updated.madeLate, 0)
        // Whoever has taken it out again doesn't get it back.
        let without = ["TB Item Identifiers": theirs, "TB Default Item Identifiers": [NSToolbarItem.Identifier.browse.rawValue] + old]
        let make = ToolbarController.toMake(without, defaults: updated.toolbarDefaultItemIdentifiers(updated.toolbar))
        XCTAssertEqual(make.map(\.rawValue), theirs)
    }
}
