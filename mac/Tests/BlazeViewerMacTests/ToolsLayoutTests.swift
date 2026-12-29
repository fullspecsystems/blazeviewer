import XCTest

@testable import BlazeViewerMac

/// Two tools at once (task #351, a trial): which tools are on screen, and what the core is told.
final class ToolsLayoutTests: XCTestCase {
    private let details = InspectorTool.details
    private let text = InspectorTool.text
    private let transcript = InspectorTool.transcript

    private func layout(trial: Bool = true, visible: Bool = true, tab: Int = 0, tabs: [Int] = [0, 1, 2, 3], asked: Int? = nil)
        -> ToolsLayout
    {
        ToolsLayout(trial: trial, visible: visible, tab: tab, tabs: tabs, asked: asked)
    }

    /// Off for everybody: whatever was asked, it's the Inspector's one tab, and the core hears nothing new.
    func testWithoutTheTrialItsTheOneTab() {
        let one = layout(trial: false, asked: transcript)
        XCTAssertNil(one.alongside)
        XCTAssertEqual(one.tabsInBar, [0, 1, 2, 3])
        XCTAssertEqual(one.offered, [])
        XCTAssertEqual(one.bits, 0)
        XCTAssertTrue(one.shows(details))
        XCTAssertFalse(one.shows(transcript))
    }

    /// Nobody has asked yet: the button offers the other tools.
    func testTheOtherToolsAreOffered() {
        let one = layout(tab: text)
        XCTAssertNil(one.alongside)
        XCTAssertEqual(one.offered, [0, 2, 3])
        XCTAssertEqual(one.bits, 0)
    }

    /// The transcript below Details: it leaves the bar, both are on screen, and the core is told of both.
    func testATranscriptAlongsideDetails() {
        let two = layout(asked: transcript)
        XCTAssertEqual(two.alongside, transcript)
        XCTAssertEqual(two.tabsInBar, [0, 1, 2])
        XCTAssertEqual(two.offered, [])
        XCTAssertTrue(two.shows(details) && two.shows(transcript))
        XCTAssertFalse(two.shows(text))
        XCTAssertEqual(two.bits, 0b1001)
    }

    /// A photo has no transcript. The tool waits, and it's there again with the next recording.
    func testAToolThatTheFileHasntGotWaits() {
        var two = layout(tabs: [0, 1, 2], asked: transcript)
        XCTAssertNil(two.alongside)
        XCTAssertEqual(two.tabsInBar, [0, 1, 2])
        XCTAssertEqual(two.bits, 0)
        XCTAssertFalse(two.shows(transcript))
        two.tabs = [0, 3]
        XCTAssertEqual(two.alongside, transcript)
        XCTAssertEqual(two.tabsInBar, [0])
    }

    /// Hidden or closed, nothing is on screen and the core is back at the one tab.
    func testAHiddenInspectorShowsNoTool() {
        let hidden = layout(visible: false, asked: transcript)
        XCTAssertNil(hidden.alongside)
        XCTAssertEqual(hidden.bits, 0)
        XCTAssertFalse(hidden.shows(details) || hidden.shows(transcript))
        XCTAssertEqual(hidden.offered, [])
    }

    /// The open tab is never alongside itself.
    func testTheOpenTabIsntAlongsideItself() {
        let one = layout(tab: transcript, asked: transcript)
        XCTAssertNil(one.alongside)
        XCTAssertEqual(one.tabsInBar, [0, 1, 2, 3])
        XCTAssertEqual(one.bits, 0)
    }
}
