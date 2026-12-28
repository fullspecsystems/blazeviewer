import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class FullScreenShortcutTests: XCTestCase {
    private func menu(_ modifiers: NSEvent.ModifierFlags, hiddenTwin: Bool = false) -> NSMenu {
        let main = NSMenu()
        let view = NSMenu(title: "View")
        let top = NSMenuItem()
        top.submenu = view
        main.addItem(NSMenuItem(title: "File", action: nil, keyEquivalent: ""))
        main.addItem(top)
        func add(_ modifiers: NSEvent.ModifierFlags, hidden: Bool) {
            let item = NSMenuItem(
                title: "Enter Full Screen", action: #selector(NSWindow.toggleFullScreen(_:)),
                keyEquivalent: "f")
            item.keyEquivalentModifierMask = modifiers
            item.isHidden = hidden
            view.addItem(item)
        }
        if hiddenTwin { add([.control, .command], hidden: true) }
        add(modifiers, hidden: false)
        return main
    }

    /// With a Globe key, and without one.
    func testTheShortcutIsTheOneTheMenuShows() {
        let globe = "\u{1F310}\u{FE0E}F"
        XCTAssertEqual(FullScreenShortcut.current(in: menu(.function)), globe)
        XCTAssertEqual(FullScreenShortcut.current(in: menu(.function, hiddenTwin: true)), globe)
        XCTAssertEqual(FullScreenShortcut.current(in: menu([.control, .command])), "⌃⌘F")
    }

    /// In the Mac's own full screen the item says Exit, the hidden twin with it, and nothing else is renamed.
    func testTheItemIsNamedForWhatItWouldDo() {
        let main = menu(.function, hiddenTwin: true)
        let view = main.items[1].submenu!
        view.addItem(NSMenuItem(title: "Quick Full Screen", action: nil, keyEquivalent: ""))
        FullScreenShortcut.name(in: main, inFullScreen: true)
        XCTAssertEqual(view.items.map(\.title), ["Exit Full Screen", "Exit Full Screen", "Quick Full Screen"])
        XCTAssertEqual(main.items[0].title, "File")
        FullScreenShortcut.name(in: main, inFullScreen: false)
        XCTAssertEqual(view.items.map(\.title), ["Enter Full Screen", "Enter Full Screen", "Quick Full Screen"])
        FullScreenShortcut.name(in: nil, inFullScreen: true)
    }

    func testNoShortcutIsEmpty() {
        XCTAssertEqual(FullScreenShortcut.current(in: nil), "")
        XCTAssertEqual(FullScreenShortcut.current(in: NSMenu()), "")
        XCTAssertEqual(FullScreenShortcut.label(key: "", modifiers: .command), "")
    }
}
