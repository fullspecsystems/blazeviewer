import XCTest

@testable import BlazeViewerMac

final class TrashSoundTests: XCTestCase {
    /// The Mac has the sound where Blaze looks for it. Nothing is played here.
    func testTheMacHasIt() throws {
        guard FileManager.default.fileExists(atPath: TrashSound.file.path) else { throw XCTSkip("not on this Mac") }
        XCTAssertNotNil(TrashSound.load())
    }
}
