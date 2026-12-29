import AppKit
import BlazeMacFfi
import XCTest

@testable import BlazeViewerMac

@MainActor
final class KeyNameTests: XCTestCase {
    /// A press as the key monitor hears of it: the key's place, and what the core says it counts as.
    private func called(_ core: AppCoreHandle, _ keyCode: UInt16) throws -> String {
        let position = try XCTUnwrap(KeyMap.blazeKeyName(for: keyCode))
        let name = core.key_pressed(position, "", false, false).toString()
        _ = core.key_released(position)
        return name
    }

    /// The monitor knows Escape, Return, Tab and two arrows by name, and the name is the core's. It was the key map's
    /// until the monitor began to ask the core what a press counts as (task #343): "Escape" and "Return" matched
    /// nothing then, and in the transcript's search Escape didn't leave and Return didn't go to what was found. A test
    /// that spelled the names out itself couldn't notice.
    func testTheMonitorKnowsTheKeysByTheCoresNames() throws {
        let core = AppCoreHandle(800, 600, 2)
        let (escape, enter, numpadEnter) = (try called(core, 0x35), try called(core, 0x24), try called(core, 0x4C))
        XCTAssertEqual(escape, KeyMap.Name.escape)
        XCTAssertEqual(enter, KeyMap.Name.enter)
        XCTAssertEqual(numpadEnter, KeyMap.Name.numpadEnter)
        XCTAssertEqual(try called(core, 0x30), KeyMap.Name.tab)
        XCTAssertEqual(try called(core, 0x7E), KeyMap.Name.up)
        XCTAssertEqual(try called(core, 0x7D), KeyMap.Name.down)

        // What they do while the transcript's search is typed in, from the press on.
        typealias Key = CoreModel.TranscriptKey
        XCTAssertEqual(Key.kind(for: escape, composing: false), .leave)
        XCTAssertEqual(Key.kind(for: enter, composing: false), .go)
        XCTAssertEqual(Key.kind(for: numpadEnter, composing: false), .go)
        XCTAssertEqual(Key.kind(for: try called(core, 0x7D), composing: false), .next)
        XCTAssertEqual(Key.kind(for: try called(core, 0x7E), composing: false), .previous)
    }
}
