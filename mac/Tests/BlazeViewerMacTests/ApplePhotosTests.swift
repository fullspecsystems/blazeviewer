import XCTest

@testable import BlazeViewerMac

final class ApplePhotosTests: XCTestCase {
    func testAProblemSaysWhatToDoAboutIt() {
        XCTAssertNil(ApplePhotos.problem(status: 0, said: ""))
        let refused = "execution error: Not authorized to send Apple events to Photos. (-1743)"
        XCTAssertTrue(ApplePhotos.problem(status: 1, said: refused)!.contains("Automation"))
        let gone = "execution error: Photos got an error: Can’t get media item id. (-1728)"
        XCTAssertEqual(
            ApplePhotos.problem(status: 1, said: gone), "Couldn’t show this photo in Apple Photos")
    }

    /// The id is an argument of the script. It never becomes part of it.
    func testNoIdEndsUpInTheScript() {
        XCTAssertEqual(ApplePhotos.script.first, "on run {photo}")
        XCTAssertFalse(ApplePhotos.script.joined().contains("\\("))
    }
}
