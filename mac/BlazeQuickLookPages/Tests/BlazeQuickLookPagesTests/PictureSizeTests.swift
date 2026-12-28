import XCTest
@testable import BlazeQuickLookPages

final class PictureSizeTests: XCTestCase {
    func testAPictureIsNeverEnlargedAndALabelIsAtHalfItsPixels() {
        let size = { (w: Int, h: Int, per: Int) in PictureSize.points(width: w, height: h, perPoint: per) }
        XCTAssertEqual(size(2560, 1440, 1), CGSize(width: 1280, height: 720), "a full-size drawing at 2x")
        XCTAssertEqual(size(300, 200, 1), CGSize(width: 300, height: 200), "a small raster as it is")
        XCTAssertEqual(size(794, 272, 2), CGSize(width: 397, height: 136), "35 mm of 12 mm tape, four times as large")
        XCTAssertEqual(size(2560, 200, 2), CGSize(width: 1280, height: 100), "a long label fills the width")
        XCTAssertEqual(size(0, 0, 0), CGSize(width: 1, height: 1))
    }
}
