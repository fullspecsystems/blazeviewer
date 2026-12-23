import AppKit
import XCTest

@testable import BlazeViewerMac

/// The Albums panel's symbols for a photo library's media types (task #88).
final class MediaTypeIconsTests: XCTestCase {
    /// As many as the core has kinds (`MediaKind::ALL` in blaze-source), in the same order. A name
    /// that doesn't exist would leave a gap in the row.
    @MainActor
    func testEveryMediaTypeHasASymbolThatExists() {
        XCTAssertEqual(FolderTreePanelView.mediaIcons.count, 15)
        for name in FolderTreePanelView.mediaIcons {
            XCTAssertNotNil(NSImage(systemSymbolName: name, accessibilityDescription: nil), name)
        }
        XCTAssertEqual(FolderTreePanelView.mediaIcons.first, "video")
        XCTAssertEqual(FolderTreePanelView.mediaIcons.last, "r.square.on.square")
    }
}
