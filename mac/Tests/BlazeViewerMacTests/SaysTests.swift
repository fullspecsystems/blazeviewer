import AppKit
import XCTest

@testable import BlazeViewerMac

/// What assistive programs are told (task #427). For an AppKit control the system asks the cell, so these ask the cell too.
@MainActor
final class SaysTests: XCTestCase {
    /// A button with a chevron and no name is "Forward" for a screen reader. `says` names its cell, which is what the system asks: Browse's
    /// triangles said "Expand Day 2" to the button alone, and a screen reader went on hearing "Forward".
    func testANamedButtonHasItsNameForOthers() throws {
        let button = NSButton()
        button.image = NSImage(systemSymbolName: "chevron.right", accessibilityDescription: nil)
        button.says("Expand Day 2")
        XCTAssertEqual(button.cell?.accessibilityLabel(), "Expand Day 2")
        XCTAssertEqual(button.said, "Expand Day 2")
        button.says("Collapse Day 2")
        XCTAssertEqual(button.said, "Collapse Day 2")
    }

    /// The same for a search field and a text field, which had their names on the control.
    func testANamedFieldHasItsNameForOthers() {
        let search = NSSearchField()
        search.says("Filter by name")
        XCTAssertEqual(search.cell?.accessibilityLabel(), "Filter by name")
        let field = NSTextField(string: "Day 2")
        field.says("Name")
        XCTAssertEqual(field.said, "Name")
    }

    /// What only repeats the text beside it isn't there for a screen reader: a count beside a name, an icon, the eye.
    func testWhatSaysNothingIsNotFound() {
        let count = NSTextField(labelWithString: "12")
        XCTAssertTrue(count.isSaid)
        count.saysNothing()
        XCTAssertFalse(count.isSaid)
        XCTAssertEqual(count.cell?.isAccessibilityElement(), false)
        let icon = NSImageView()
        icon.image = NSImage(systemSymbolName: "arrow.down.circle", accessibilityDescription: nil)
        icon.saysNothing()
        XCTAssertFalse(icon.isSaid)
    }

    /// A thumbnail in the left panel is one button for a screen reader. It says its name in the words of Browse's rows and tiles, and that it's the one
    /// in the viewer.
    func testAThumbnailSaysItsNameAndWhereItIs() {
        XCTAssertEqual(ThumbCell.said("d_2.jpg", inViewer: false), "d_2.jpg")
        XCTAssertEqual(ThumbCell.said("d_2.jpg", inViewer: true), "d_2.jpg, in the viewer")
    }

    /// Each of a command's two shortcut buttons says the command first: there are over a hundred "Add" in Settings > Shortcuts.
    func testAShortcutButtonSaysItsCommand() {
        XCTAssertEqual(ShortcutsPane.slotName("Next Photo", "Space", first: true), "Next Photo, Space")
        XCTAssertEqual(ShortcutsPane.slotName("Next Photo", "⇧ X", first: false), "Next Photo, ⇧ X")
        XCTAssertEqual(ShortcutsPane.slotName("Next Photo", "", first: true), "Set a shortcut for Next Photo")
        XCTAssertEqual(ShortcutsPane.slotName("Next Photo", "", first: false), "Add a shortcut for Next Photo")
    }
}
