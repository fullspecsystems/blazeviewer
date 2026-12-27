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
}
