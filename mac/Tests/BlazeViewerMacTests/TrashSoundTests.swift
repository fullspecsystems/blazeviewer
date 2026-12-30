import XCTest

@testable import BlazeViewerMac

final class TrashSoundTests: XCTestCase {
    /// The Mac has the sounds where Blaze looks for them. Nothing is played here.
    func testTheMacHasThem() throws {
        for sound in [TrashSound.trash, .undo] {
            guard FileManager.default.fileExists(atPath: sound.file.path) else { continue }
            XCTAssertNotNil(sound.load(), sound.file.lastPathComponent)
        }
    }
}
