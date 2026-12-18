import Foundation
import XCTest

@testable import BlazeQuickLookPages

final class VideoPageTests: XCTestCase {
    private let facts = "P\tDuration\t1:02:03\nP\tDimensions\t1920 × 1080\nH\tAudio\nP\tTrack 1\tE-AC-3 5.1 <English>\n"

    func testFactsParseIntoRows() {
        XCTAssertEqual(VideoPage.rows(facts), [
            .pair("Duration", "1:02:03"),
            .pair("Dimensions", "1920 × 1080"),
            .heading("Audio"),
            .pair("Track 1", "E-AC-3 5.1 <English>"),
        ])
        XCTAssertEqual(VideoPage.rows(""), [])
        XCTAssertEqual(VideoPage.rows("X\tjunk\nP\tonly-label\n"), [], "malformed lines are dropped")
    }

    func testThePageShowsThePosterAndEscapedFacts() {
        let html = String(decoding: VideoPage.html(rows: VideoPage.rows(facts), hasPoster: true, posterSize: CGSize(width: 1280, height: 720)), as: UTF8.self)
        XCTAssertTrue(html.contains("src=\"cid:poster\""))
        XCTAssertTrue(html.contains("&lt;English&gt;"))
        XCTAssertFalse(html.contains("<English>"))
        XCTAssertTrue(html.contains("<th colspan=2>Audio</th>"))
        XCTAssertTrue(html.contains("img-src cid:"), "the CSP admits only the attached poster")
    }

    func testMarkupInsideACombiningClusterIsEscaped() {
        // "<" followed by a combining mark is one Swift Character, not "<": escaping by
        // Character let the delimiter through (task #172 review). A track title is the file's.
        let hostile = "<\u{0338}b onmouseover=x>\"\u{0301}'\u{0301}&\u{0301}"
        let page = String(decoding: VideoPage.html(rows: [.pair("Track 1", hostile)], hasPoster: false, posterSize: .zero), as: UTF8.self)
        let cell = page.components(separatedBy: "<td>").last ?? ""
        let value = cell.components(separatedBy: "</td>").first ?? ""
        for delimiter in ["<", ">", "\"", "'"] {
            XCTAssertFalse(value.unicodeScalars.contains { String($0) == delimiter }, "raw \(delimiter) in \(value)")
        }
        XCTAssertTrue(value.hasPrefix("&lt;\u{0338}b"), value)
        XCTAssertEqual(HTML.escape(hostile), VideoPage.escape(hostile))
    }

    func testWithoutAPosterThereIsNoImage() {
        let html = String(decoding: VideoPage.html(rows: VideoPage.rows(facts), hasPoster: false, posterSize: .zero), as: UTF8.self)
        XCTAssertFalse(html.contains("<img"))
    }

    func testTheSizeFollowsThePosterWithinBounds() {
        let wide = VideoPage.contentSize(posterSize: CGSize(width: 1280, height: 720), rowCount: 6)
        XCTAssertEqual(wide.width, 800, accuracy: 0.5)
        XCTAssertGreaterThan(wide.height, 450)
        let tall = VideoPage.contentSize(posterSize: CGSize(width: 720, height: 1280), rowCount: 4)
        XCTAssertLessThanOrEqual(tall.height, 900)
        let none = VideoPage.contentSize(posterSize: .zero, rowCount: 3)
        XCTAssertGreaterThan(none.height, 0)
    }
}
