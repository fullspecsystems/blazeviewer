import AppKit
import XCTest

@testable import BlazeViewerMac

/// On a pasteboard of the test's own, never on the one that somebody is using.
final class FileClipboardTests: XCTestCase {
    private var pasteboard: NSPasteboard!

    override func setUp() { pasteboard = NSPasteboard(name: .init("blaze-test-\(UUID().uuidString)")) }
    override func tearDown() { pasteboard.releaseGlobally() }

    func testFilesAndFoldersComeBackAsTheyWere() {
        let files = ["/Volumes/Nobody/Trip 1/a b.jpg", "/Volumes/Nobody/Trip 1/", "/Volumes/Nobody/50% off?#.png", "/Volumes/Nobody/Köln.jpg"]
        XCTAssertTrue(FileClipboard.write(files, to: pasteboard))
        XCTAssertEqual(FileClipboard.read(from: pasteboard), files)
    }

    /// As the Finder writes them: a URL each, and a folder's ends with a slash.
    func testWhatTheFinderWrites() {
        pasteboard.clearContents()
        pasteboard.writeObjects([
            NSURL(string: "file:///Volumes/Nobody/Trip/")!, NSURL(string: "file:///Volumes/Nobody/all.zip")!,
        ])
        XCTAssertEqual(FileClipboard.read(from: pasteboard), ["/Volumes/Nobody/Trip/", "/Volumes/Nobody/all.zip"])
    }

    func testTextAndLinksAreNoFiles() {
        pasteboard.clearContents()
        pasteboard.setString("/Volumes/Nobody/a.jpg", forType: .string)
        XCTAssertEqual(FileClipboard.read(from: pasteboard), [])
        pasteboard.clearContents()
        pasteboard.writeObjects([NSURL(string: "https://example.com/a.jpg")!])
        XCTAssertEqual(FileClipboard.read(from: pasteboard), [])
    }

    /// The very same files by another program aren't Blaze's own any more: then it's about exactly those, without what belongs to them.
    func testWhoeverWroteLast() {
        let pasteboard = NSPasteboard(name: .init("blaze-test-\(UUID().uuidString)"))
        defer { pasteboard.releaseGlobally() }
        XCTAssertFalse(FileClipboard.isOurs(pasteboard))
        let files = ["/Volumes/Nobody/a.jpg"]
        XCTAssertTrue(FileClipboard.write(files, to: pasteboard))
        XCTAssertTrue(FileClipboard.isOurs(pasteboard))
        pasteboard.clearContents()
        pasteboard.writeObjects([NSURL(fileURLWithPath: files[0])])
        XCTAssertEqual(FileClipboard.read(from: pasteboard), files)
        XCTAssertFalse(FileClipboard.isOurs(pasteboard))
    }
}
