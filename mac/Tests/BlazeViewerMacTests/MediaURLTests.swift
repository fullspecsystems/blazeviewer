import XCTest

@testable import BlazeViewerMac

final class MediaURLTests: XCTestCase {
    /// A folder gets a slash at the end when the disk was asked what it is.
    func testTheDiskIsntAsked() {
        XCTAssertEqual(URL(fileURLWithPath: "/usr/lib").absoluteString, "file:///usr/lib/")
        XCTAssertEqual(URL.media("/usr/lib").absoluteString, "file:///usr/lib")
        let odd = "/Volumes/A share/100% größer #1?.mov"
        XCTAssertEqual(URL.media(odd).path, odd)
        XCTAssertTrue(URL.media(odd).isFileURL)
    }

    /// The icon in the title bar costs questions to the disk on the app's own thread. On this Mac's own disk that's
    /// nothing. On another drive of this Mac it waits for a first answer. On a share it waits for the pointer, too:
    /// nobody who only looks at photos pays for an icon that shows itself only under the pointer (task #345).
    func testWhichFileStandsInTheTitleBar() {
        let here = "/Users/me/Pictures/a.jpg"
        XCTAssertEqual(TitleBarFile.of(here, elsewhere: false, onShare: false), .now(.media(here)))
        let drive = "/Volumes/Photos 2019/a.jpg"
        XCTAssertEqual(TitleBarFile.of(drive, elsewhere: true, onShare: false), .onceItAnswers(.media(drive)))
        let share = "/Volumes/Media/a.jpg"
        XCTAssertEqual(TitleBarFile.of(share, elsewhere: true, onShare: true), .whenPointedAt(.media(share)))
        // A share can be mounted anywhere, also where the system's own disk is.
        let odd = "/Users/me/nas/a.jpg"
        XCTAssertEqual(TitleBarFile.of(odd, elsewhere: false, onShare: true), .whenPointedAt(.media(odd)))
        // Nothing open, or something inside an archive.
        XCTAssertEqual(TitleBarFile.of("", elsewhere: false, onShare: false), .none)
        XCTAssertEqual(TitleBarFile.of("", elsewhere: true, onShare: true), .none)
    }

    /// Where the title is in the title bar, from the window's left edge: after the three round buttons, as wide as
    /// the longer of its two lines, with room for the icon. The buttons of the toolbar to its right aren't the title.
    func testThePointerIsOverTheTitleOnlyWhereTheTitleIs() {
        let short = TitleBarFile.titleSpan(after: 72, title: "a.jpg", subtitle: "photos · 2 of 13")
        XCTAssertEqual(short.lowerBound, 72)
        XCTAssertTrue(short.contains(100), "the icon's own place")
        XCTAssertTrue(short.contains(150), "the subtitle is the longer line here")
        XCTAssertFalse(short.contains(60), "the round buttons")
        XCTAssertFalse(short.contains(400), "the toolbar's buttons")
        let long = TitleBarFile.titleSpan(after: 72, title: "a much longer name for a photograph.jpeg", subtitle: "")
        XCTAssertGreaterThan(long.upperBound, short.upperBound)
        let none = TitleBarFile.titleSpan(after: 72, title: "", subtitle: "")
        XCTAssertLessThan(none.upperBound - none.lowerBound, 80, "room for the icon and little else")
    }
}
