import AppKit
import XCTest

@testable import BlazeViewerMac

@MainActor
final class TextFocusTests: XCTestCase {
    private func key(_ code: UInt16, _ characters: String = "") -> NSEvent {
        NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0,
            windowNumber: 0, context: nil, characters: characters,
            charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code)!
    }

    private func field(_ text: String, editable: Bool = true) -> NSTextView {
        let view = NSTextView(frame: NSRect(x: 0, y: 0, width: 300, height: 40))
        view.string = text
        view.isEditable = editable
        view.setSelectedRange(NSRange(location: (text as NSString).length, length: 0))
        return view
    }

    /// Typing "hello" and pressing ⌘⌫ clears the line. It used to trash the photo behind it.
    func testEditingKeysStayInAField() {
        let ask = field("hello")
        XCTAssertTrue(TextFocus.take("delete", event: key(0x33, "\u{7F}"), in: ask))
        XCTAssertEqual(ask.string, "")
        for id in ["prev_folder", "next_folder", "open_parent", "delete_permanent"] {
            XCTAssertTrue(TextFocus.take(id, event: key(0x7B), in: field("hello")), id)
        }
        XCTAssertTrue(TextFocus.take("undo", event: key(0x06, "z"), in: ask))
    }

    /// A click on the menu, or a key that means nothing to text, is about the photo.
    func testOtherCommandsReachThePhoto() {
        let ask = field("hello")
        XCTAssertFalse(TextFocus.take("delete", event: nil, in: ask))
        XCTAssertFalse(TextFocus.take("open_file", event: key(0x1F, "o"), in: ask))
        XCTAssertEqual(ask.string, "hello")
    }

    /// Text that can only be selected, as in Details, takes Copy while something is selected.
    func testSelectableTextTakesOnlyCopy() {
        let details = field("Canon EOS R5", editable: false)
        XCTAssertFalse(TextFocus.take("copy", event: key(0x08, "c"), in: details))
        XCTAssertFalse(TextFocus.take("delete", event: key(0x33, "\u{7F}"), in: details))
        XCTAssertFalse(TextFocus.take("undo", event: key(0x06, "z"), in: details))
        XCTAssertFalse(TextFocus.take("prev_folder", event: key(0x7B), in: details))
    }

    /// ⌘A that comes through the menu was cleared in Shortcuts. A click there still selects.
    func testSelectAllByKeyIsTheKeymaps() {
        XCTAssertTrue(TextFocus.isLeftover("select_all", event: key(0x00, "a")))
        XCTAssertFalse(TextFocus.isLeftover("select_all", event: nil))
        XCTAssertFalse(TextFocus.isLeftover("copy", event: key(0x08, "c")))
    }

    func testTheScreenStaysOnOnlyWhileAsked() {
        let awake = DisplayAwake()
        XCTAssertFalse(awake.isOn)
        awake.set(true)
        awake.set(true)
        XCTAssertTrue(awake.isOn)
        awake.set(false)
        XCTAssertFalse(awake.isOn)
    }
}
