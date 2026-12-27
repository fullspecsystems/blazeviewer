import XCTest

@testable import BlazeViewerMac

@MainActor
final class LaunchPathTests: XCTestCase {
    /// macOS hands a path from the command line over a second time, in words of its own.
    func testTheSamePathInOtherWords() {
        func plain(_ path: String) -> String { Launch.plainPath(.media(path)) }
        for (one, other) in [
            ("/Users/Shared/", "/Users/Shared"),
            ("/Users/../Users/./Shared", "/Users/Shared"),
            ("/private/tmp/a b.jpg", "/tmp/a b.jpg"),
            ("/private/var/folders/x", "/var/folders/x"),
            ("/Volumes/NAS/Caf\u{65}\u{301}.jpg", "/Volumes/NAS/Caf\u{e9}.jpg"),
        ] {
            XCTAssertEqual(plain(one), plain(other))
        }
        XCTAssertNotEqual(plain("/private/notes.jpg"), plain("/notes.jpg"))
        XCTAssertNotEqual(plain("/tmp/a.jpg"), plain("/tmp/b.jpg"))
        XCTAssertEqual(plain("a.jpg"), FileManager.default.currentDirectoryPath + "/a.jpg")
        XCTAssertEqual(plain("/"), "/")
    }

    /// Each path is dropped once, and everything else goes through.
    func testTheSecondDeliveryIsDroppedOnce() {
        Launch.recordArgvPaths(["/tmp/one.jpg", "/Volumes/Blaze Test Share/two.jpg"])
        let urls = ["/private/tmp/one.jpg", "/Volumes/Blaze Test Share/two.jpg", "/tmp/three.jpg"]
            .map(URL.media)
        XCTAssertEqual(Launch.filterLaunchEcho(urls).map(\.path), ["/tmp/three.jpg"])
        XCTAssertEqual(Launch.filterLaunchEcho(urls).count, 3)
    }
}
