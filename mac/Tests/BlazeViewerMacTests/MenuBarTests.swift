import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class MenuBarTests: XCTestCase {
    private func item(_ id: String, in menu: NSMenu) -> NSMenuItem? {
        for item in menu.items {
            if item.representedObject as? String == id { return item }
            if let sub = item.submenu, let found = self.item(id, in: sub) { return found }
        }
        return nil
    }

    /// Behind a question nothing happens by a menu command or its shortcut: Command-Delete deleted the next photo while the question asked about the one before (Fabio,
    /// 2026-12-31).
    func testBehindAQuestionTheMenuDoesNothing() throws {
        _ = NSApplication.shared
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        let bar = MenuBar(model: model)
        let menu = try XCTUnwrap(bar.currentMenu)
        var beeps = 0
        bar.beep = { beeps += 1 }
        let browse = try XCTUnwrap(item("browse", in: menu))
        let choose = { NSApp.sendAction(try XCTUnwrap(browse.action), to: browse.target, from: browse) }
        let was = model.browse.state.visible
        _ = try choose()
        XCTAssertNotEqual(model.browse.state.visible, was, "the command works")
        model.alertUp = true
        XCTAssertTrue(model.isAsking)
        _ = try choose()
        XCTAssertNotEqual(model.browse.state.visible, was, "nothing happens behind the question")
        model.alertUp = false
        _ = try choose()
        XCTAssertEqual(model.browse.state.visible, was)
        XCTAssertEqual(beeps, 1, "only for the one that couldn't be had")
    }

    /// Nor by a button of the toolbar or a panel, which VoiceOver can press behind a question (task #446).
    func testBehindAQuestionNoButtonDoesAnything() throws {
        _ = NSApplication.shared
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        let was = model.browse.state.visible
        model.alertUp = true
        model.toolbarAction("browse")
        model.panelAction("browse")
        XCTAssertEqual(model.browse.state.visible, was, "nothing happens behind the question")
        model.alertUp = false
        model.toolbarAction("browse")
        XCTAssertNotEqual(model.browse.state.visible, was, "and afterwards it works")
        model.panelAction("browse")
        XCTAssertEqual(model.browse.state.visible, was)
    }

    /// While the menu is open they're gray, except for those that are about Blaze. Afterwards each is as it was.
    func testBehindAQuestionTheMenuIsGray() throws {
        _ = NSApplication.shared
        let model = CoreModel(testPlaces: BrowsePlaces(favorites: [], drives: []))
        let bar = MenuBar(model: model)
        let menu = try XCTUnwrap(bar.currentMenu)
        let ids = ["quit", "about", "settings", "browse", "open_folder", "delete", "undo", "next"]
        let enabled = { try ids.map { try XCTUnwrap(self.item($0, in: menu), $0).isEnabled } }
        let before = try enabled()
        XCTAssertTrue(before[3] && before[4], "\(before)")
        bar.holdBack()
        XCTAssertEqual(try enabled(), [true, true, true, false, false, false, false, false])
        // Each menu says anew what can be done as it opens, and stays gray (Fabio).
        let file = try XCTUnwrap(item("delete", in: menu)?.menu)
        let isOn = { try XCTUnwrap(self.item("open_folder", in: menu)) }
        try isOn().isEnabled = true
        file.delegate?.menuNeedsUpdate?(file)
        XCTAssertFalse(try isOn().isEnabled)
        bar.letGo()
        XCTAssertEqual(try enabled(), before)
        file.delegate?.menuNeedsUpdate?(file)
        XCTAssertTrue(try isOn().isEnabled)
    }

    func testQuittingIsAlwaysPossible() {
        XCTAssertTrue(MenuBar.mayAct("quit", asking: true))
        XCTAssertFalse(MenuBar.mayAct("delete", asking: true))
        XCTAssertFalse(MenuBar.mayAct(nil, asking: true))
        XCTAssertTrue(MenuBar.mayAct("delete", asking: false) && MenuBar.mayAct(nil, asking: false))
    }
}
