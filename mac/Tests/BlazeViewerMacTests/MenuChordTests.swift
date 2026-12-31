import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class MenuChordTests: XCTestCase {
    private final class Count: NSObject {
        var done: [String] = []
        @objc func fire(_ sender: NSMenuItem) { done.append(sender.representedObject as? String ?? "") }
    }

    /// File, Edit and Go with the items as the app has them: their ids, keys and modifiers. ⌘⌫ and ⌘Z are in the menu and
    /// not in the keymap, and so are the arrows with ⌘.
    private func menu(_ count: Count) -> NSMenu {
        let main = NSMenu()
        func add(_ title: String, _ items: [(String, String, NSEvent.ModifierFlags)]) {
            let menu = NSMenu(title: title)
            let top = NSMenuItem()
            top.submenu = menu
            main.addItem(top)
            for (id, key, modifiers) in items {
                let item = NSMenuItem(title: id, action: #selector(Count.fire(_:)), keyEquivalent: key)
                item.keyEquivalentModifierMask = modifiers
                item.target = count
                item.representedObject = id
                menu.addItem(item)
            }
        }
        add("File", [("delete", "\u{8}", .command), ("delete_permanent", "\u{8}", [.command, .option])])
        add("Edit", [("undo", "z", .command)])
        add(
            "Go",
            [
                ("open_parent", "\u{F700}", .command), ("prev_folder", "\u{F702}", .command),
                ("next_folder", "\u{F703}", .command), ("prev_month", "\u{F702}", [.command, .option]),
                ("next_month", "\u{F703}", [.command, .option]),
            ])
        return main
    }

    /// AppKit sends a menu item's action through the application, and a test that runs alone has none yet: the menu then
    /// says it has done the command and has done nothing.
    override func setUp() { _ = NSApplication.shared }

    /// A press as the keyboard sends it. `again`: the key is still held from the press before. Made as a keyboard event
    /// and not with `NSEvent.keyEvent`: only so does AppKit know the key above Return for the menu's ⌘⌫.
    private func key(_ code: CGKeyCode, _ flags: CGEventFlags = .maskCommand, again: Bool = false, up: Bool = false) -> NSEvent {
        let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: !up)!
        event.flags = flags
        event.setIntegerValueField(.keyboardEventAutorepeat, value: again ? 1 : 0)
        return NSEvent(cgEvent: event)!
    }

    /// ⌘ with a letter, whatever keyboard layout the Mac that runs this has.
    private func letter(_ typed: String, _ code: UInt16, again: Bool = false) -> NSEvent {
        NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: 0, context: nil,
            characters: typed, charactersIgnoringModifiers: typed, isARepeat: again, keyCode: code)!
    }

    private func backspace(_ flags: CGEventFlags = .maskCommand, again: Bool = false, up: Bool = false) -> NSEvent {
        key(51, flags, again: again, up: up)
    }
    /// An arrow has the Globe key's flag and the number pad's with every press.
    private func arrow(_ code: CGKeyCode, _ flags: CGEventFlags = .maskCommand, again: Bool = false) -> NSEvent {
        key(code, flags.union([.maskSecondaryFn, .maskNumericPad]), again: again)
    }
    private let (left, right, up): (CGKeyCode, CGKeyCode, CGKeyCode) = (123, 124, 126)

    /// Which item a press belongs to, so that the command of a gray one can say why nothing happens.
    func testAPressBelongsToOneItem() {
        let trash = NSMenuItem(title: "Move to Trash", action: nil, keyEquivalent: "\u{8}")
        let now = NSMenuItem(title: "Delete Immediately…", action: nil, keyEquivalent: "\u{8}")
        now.keyEquivalentModifierMask = [.command, .option]
        let press = backspace()
        XCTAssertNotEqual(press.charactersIgnoringModifiers, trash.keyEquivalent, "the keyboard says it differently")
        XCTAssertTrue(MenuChord.isFor(trash, press))
        XCTAssertFalse(MenuChord.isFor(now, press))
        XCTAssertTrue(MenuChord.isFor(now, backspace([.maskCommand, .maskAlternate])))
        XCTAssertFalse(MenuChord.isFor(NSMenuItem(title: "No key", action: nil, keyEquivalent: ""), press))
    }

    /// Return that's still down from the menu answers no question. Pressed anew it does, and so do all other keys.
    func testAHeldReturnAnswersNothing() {
        let (enter, space, esc): (CGKeyCode, CGKeyCode, CGKeyCode) = (36, 49, 53)
        func held(_ code: CGKeyCode, again: Bool, up: Bool = false) -> Bool {
            CoreModel.isHeldAnswer(key(code, [], again: again, up: up))
        }
        for code in [enter, 76, space] {
            XCTAssertTrue(held(code, again: true), "\(code)")
            XCTAssertFalse(held(code, again: false), "\(code)")
            XCTAssertFalse(held(code, again: false, up: true), "\(code)")
        }
        XCTAssertFalse(held(esc, again: true), "Esc only ever cancels")
    }

    /// What the key monitor does with a ⌘ chord that isn't in the keymap: AppKit gets it, or doesn't.
    private func send(_ event: NSEvent, to main: NSMenu) {
        if MenuChord.passesOn(event, bound: false, usedByBrowse: false, menu: main) { _ = main.performKeyEquivalent(with: event) }
    }

    /// A key that's held is the menu's command once. The core does nothing with a repeated press, and the menu bar
    /// knows nothing of that: AppKit does an item's command for every repeat it's given. A held ⌘⌫ took a photo to the
    /// Trash with each of them, eleven in two and a half seconds, by the photo and in Browse.
    func testAHeldChordIsTheMenusCommandOnce() {
        let count = Count()
        let main = menu(count)
        // What AppKit does with a repeat, if it gets one.
        XCTAssertTrue(main.performKeyEquivalent(with: backspace(again: true)))
        XCTAssertEqual(count.done, ["delete"], "the menu doesn't tell a repeat from a press")

        count.done = []
        for event in [backspace(), backspace(again: true), backspace(again: true), backspace(again: true)] { send(event, to: main) }
        XCTAssertEqual(count.done, ["delete"], "one press, held: one file")
        // Let go and pressed again, it's the command again.
        XCTAssertTrue(MenuChord.passesOn(backspace(up: true), bound: false, usedByBrowse: false, menu: main), "the key coming up")
        send(backspace(), to: main)
        XCTAssertEqual(count.done, ["delete", "delete"])

        // The same for one that asks first, and for Undo.
        count.done = []
        for again in [false, true, true] {
            send(backspace([.maskCommand, .maskAlternate], again: again), to: main)
            send(letter("z", 6, again: again), to: main)
        }
        XCTAssertEqual(count.done, ["delete_permanent", "undo"])
        // A key held before ⌘ came down: Backspace alone goes back through the photos while it's held.
        count.done = []
        send(backspace(again: true), to: main)
        XCTAssertEqual(count.done, [])
    }

    /// From folder to folder and from month to month it goes on while the key is held: somebody may go through folders
    /// that way, and it changes no file (the team lead, 2026-12-29). Up to the enclosing folder is once per press.
    func testTheStepsGoOnWhileHeld() {
        let count = Count()
        let main = menu(count)
        for again in [false, true, true] {
            send(arrow(right, again: again), to: main)
            send(arrow(left, [.maskCommand, .maskAlternate], again: again), to: main)
        }
        XCTAssertEqual(count.done, ["next_folder", "prev_month", "next_folder", "prev_month", "next_folder", "prev_month"])
        count.done = []
        for again in [false, true, true] { send(arrow(up, again: again), to: main) }
        XCTAssertEqual(count.done, ["open_parent"])
        // Which item it is goes by the key and by every modifier that counts.
        XCTAssertTrue(MenuChord.steps(arrow(left), in: main))
        XCTAssertFalse(MenuChord.steps(arrow(right, [.maskCommand, .maskShift]), in: main))
        XCTAssertFalse(MenuChord.steps(arrow(right, []), in: main), "the plain arrow is the keymap's")
        XCTAssertFalse(MenuChord.steps(backspace(), in: main))
        XCTAssertFalse(MenuChord.steps(arrow(right), in: nil))
    }

    /// What the keymap binds, or Browse has just used, was never the menu's as well.
    func testAChordThatsTakenIsntTheMenus() {
        let main = menu(Count())
        XCTAssertFalse(MenuChord.passesOn(backspace(), bound: true, usedByBrowse: false, menu: main))
        XCTAssertFalse(MenuChord.passesOn(backspace(), bound: false, usedByBrowse: true, menu: main))
        XCTAssertFalse(MenuChord.passesOn(arrow(right, again: true), bound: false, usedByBrowse: true, menu: main))
        XCTAssertFalse(MenuChord.passesOn(arrow(right, again: true), bound: true, usedByBrowse: false, menu: main))
    }
}
