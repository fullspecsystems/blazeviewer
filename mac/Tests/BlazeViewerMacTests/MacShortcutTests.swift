import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class MacShortcutTests: XCTestCase {
    /// A View menu with the item for the Mac's own full screen, and the hidden twin AppKit keeps for the other shortcut.
    /// AppKit lets a test give the Globe key to this item, but to no other.
    private func menu(_ modifiers: NSEvent.ModifierFlags, hiddenTwin: Bool = false) -> NSMenu {
        let main = NSMenu()
        let view = NSMenu(title: "View")
        let top = NSMenuItem()
        top.submenu = view
        main.addItem(NSMenuItem(title: "File", action: nil, keyEquivalent: ""))
        main.addItem(top)
        func add(_ modifiers: NSEvent.ModifierFlags, hidden: Bool) {
            let item = NSMenuItem(
                title: "Enter Full Screen", action: #selector(NSWindow.toggleFullScreen(_:)), keyEquivalent: "f")
            item.keyEquivalentModifierMask = modifiers
            item.isHidden = hidden
            view.addItem(item)
        }
        if hiddenTwin { add([.control, .command], hidden: true) }
        add(modifiers, hidden: false)
        let other = NSMenuItem(title: "Refresh", action: #selector(NSResponder.selectAll(_:)), keyEquivalent: "g")
        other.keyEquivalentModifierMask = [.control, .option]
        view.addItem(other)
        return main
    }

    private func press(
        _ typed: String, _ flags: NSEvent.ModifierFlags = [], code: UInt16 = 3, up: Bool = false
    ) -> NSEvent {
        NSEvent.keyEvent(
            with: up ? .keyUp : .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: 0,
            context: nil, characters: typed, charactersIgnoringModifiers: typed, isARepeat: false, keyCode: code)!
    }

    /// Globe-F is the Mac's own full screen (#342). The Mac's other shortcuts with the Globe key are letters, too, and
    /// they're the Mac's whether the menus hold them at that moment or not: the Window menu gets Fill and Center only
    /// when it's opened.
    func testTheGlobeKeyWithALetterIsTheMacs() {
        let none = NSMenu()
        XCTAssertTrue(MacShortcut.owns(press("f", .function), in: none))
        XCTAssertTrue(MacShortcut.owns(press("d", .function, code: 2), in: none), "dictation, not Describe")
        XCTAssertTrue(MacShortcut.owns(press("e", .function, code: 14), in: none), "Emoji & Symbols, not Export mode")
        XCTAssertTrue(MacShortcut.owns(press("f", [.function, .control]), in: none), "Window > Fill")
        XCTAssertTrue(MacShortcut.owns(press("c", [.function, .control], code: 8), in: none), "Window > Center, not Copy")
        XCTAssertTrue(MacShortcut.owns(press("A", [.function, .shift], code: 0), in: none))
        XCTAssertTrue(MacShortcut.owns(press("а", .function), in: none), "the same key on a Russian layout")
        XCTAssertTrue(MacShortcut.owns(press("f", .function), in: nil))
    }

    /// Blaze's keys stay Blaze's without the Globe key. Control-C is Copy and Control-F may be a key the person gave to
    /// a command in Settings: only the press with the Globe key is the Mac's, and then the Mac's wins.
    func testWithoutTheGlobeKeyALetterIsBlazes() {
        let main = menu(.function, hiddenTwin: true)
        XCTAssertFalse(MacShortcut.owns(press("f"), in: main))
        XCTAssertFalse(MacShortcut.owns(press("d", code: 2), in: main))
        XCTAssertFalse(MacShortcut.owns(press("F", .shift), in: main))
        XCTAssertFalse(MacShortcut.owns(press("f", .control), in: main))
        XCTAssertFalse(MacShortcut.owns(press("c", .control, code: 8), in: main))
        XCTAssertFalse(MacShortcut.owns(press("g", [.control, .option], code: 5), in: main), "another item's shortcut")
        XCTAssertFalse(MacShortcut.owns(press("f", .function, up: true), in: main), "a release is nobody's shortcut")
    }

    /// With the Globe key held, Space, Return, a digit and a sign are still Blaze's, and so are the keys that carry the
    /// Globe key's flag on every press: the arrows, Home, End, the page keys and Forward Delete. Those are held to blaze.
    func testOnlyLettersGoWithTheGlobeKey() {
        let main = menu(.function, hiddenTwin: true)
        func key(_ code: Int) -> String { String(UnicodeScalar(code)!) }
        XCTAssertFalse(MacShortcut.owns(press(" ", .function, code: 49), in: main))
        XCTAssertFalse(MacShortcut.owns(press("\r", .function, code: 36), in: main))
        XCTAssertFalse(MacShortcut.owns(press("\u{3}", .function, code: 76), in: main), "Enter, which is fn-Return")
        XCTAssertFalse(MacShortcut.owns(press("1", .function, code: 18), in: main))
        XCTAssertFalse(MacShortcut.owns(press("=", .function, code: 24), in: main))
        for (name, code) in [
            (NSLeftArrowFunctionKey, 123), (NSHomeFunctionKey, 115), (NSPageDownFunctionKey, 121),
            (NSDeleteFunctionKey, 117), (NSF5FunctionKey, 96),
        ] {
            let plain = press(key(name), [.function, .numericPad], code: UInt16(code))
            let control = press(key(name), [.function, .numericPad, .control], code: UInt16(code))
            XCTAssertFalse(MacShortcut.owns(plain, in: main))
            XCTAssertFalse(MacShortcut.owns(control, in: main))
            XCTAssertFalse(MacShortcut.mayBeFullScreen(key: key(name), modifiers: [.function, .numericPad, .control]))
        }
        XCTAssertFalse(MacShortcut.mayBeFullScreen(key: "f", modifiers: []))
        XCTAssertFalse(MacShortcut.mayBeFullScreen(key: " ", modifiers: .shift))
        XCTAssertFalse(MacShortcut.mayBeFullScreen(key: "", modifiers: .function))
    }

    /// A keyboard without a Globe key: the menu shows ⌃⌘F. That has ⌘ and goes the usual way, to the core first and
    /// then to the menus.
    func testAShortcutWithCommandGoesTheUsualWay() {
        let main = menu([.control, .command])
        XCTAssertFalse(MacShortcut.owns(press("f", [.control, .command]), in: main))
        XCTAssertTrue(MacShortcut.isFullScreen(key: "f", modifiers: [.control, .command], in: main))
        XCTAssertTrue(
            MacShortcut.isFullScreen(key: "F", modifiers: [.control, .command], in: menu(.function, hiddenTwin: true)))
    }

    /// Someone may give the Mac's full screen a shortcut of their own in System Settings, without ⌘ and without the
    /// Globe key. The menu is asked, and that press is the Mac's, too.
    func testAShortcutOfOnesOwnForFullScreenCounts() {
        let main = menu([.control, .option])
        XCTAssertTrue(MacShortcut.owns(press("f", [.control, .option]), in: main))
        XCTAssertFalse(MacShortcut.owns(press("f", .control), in: main))
        XCTAssertFalse(MacShortcut.owns(press("f", [.control, .option]), in: nil))
    }
}
