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

    /// A web page makes a file of the first kind there is.
    func testAnAnimationComesBeforeItsPicture() {
        let (picture, gif) = (Data([1]), Data([2]))
        let all = ClipboardImage.item(
            tiff: picture, animation: ("com.compuserve.gif", gif), file: "/tmp/a b.gif")
        XCTAssertEqual(all.types.map(\.rawValue), ["com.compuserve.gif", "public.tiff", "public.file-url"])
        XCTAssertEqual(all.data(forType: .init("com.compuserve.gif")), gif)
        XCTAssertEqual(all.data(forType: .tiff), picture)
        XCTAssertEqual(all.string(forType: .fileURL), "file:///tmp/a%20b.gif")
        XCTAssertEqual(ClipboardImage.item(tiff: picture, animation: nil, file: "").types, [.tiff])
    }
}
