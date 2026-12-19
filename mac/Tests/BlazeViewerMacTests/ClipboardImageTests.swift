import AppKit
import XCTest
@testable import BlazeViewerMac

final class ClipboardImageTests: XCTestCase {
    func testClipboardTIFFRetainsDisplayP3() throws {
        let p3 = try XCTUnwrap(CGColorSpace(name: CGColorSpace.displayP3))
        let profile = try XCTUnwrap(p3.copyICCData()) as Data
        let tiff = try XCTUnwrap(ClipboardImage.tiff(width: 1, height: 1,
            pixels: Data([180, 110, 60, 255]), profile: profile))
        let source = try XCTUnwrap(CGImageSourceCreateWithData(tiff as CFData, nil))
        let pasted = try XCTUnwrap(CGImageSourceCreateImageAtIndex(source, 0, nil))
        XCTAssertEqual(pasted.colorSpace?.name, CGColorSpace.displayP3)
    }
}
