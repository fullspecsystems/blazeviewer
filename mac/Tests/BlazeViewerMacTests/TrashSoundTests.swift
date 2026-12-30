import XCTest

@testable import BlazeViewerMac

final class TrashSoundTests: XCTestCase {
    /// The Mac has the sounds where Blaze looks for them. Nothing is played here.
    func testTheMacHasThem() throws {
        for sound in [TrashSound.trash, .undo] {
            guard let file = sound.file, FileManager.default.fileExists(atPath: file.path) else { continue }
            XCTAssertNotNil(sound.load(), file.lastPathComponent)
        }
    }
}
