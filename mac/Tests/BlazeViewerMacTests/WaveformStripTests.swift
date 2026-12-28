import AppKit
import XCTest

@testable import BlazeViewerMac

/// The strip of a waveform and where it is (task #326).
@MainActor final class WaveformStripTests: XCTestCase {
    private final class Source: WaveformSource {
        var key: UInt64 = 7
        var place: CGFloat = -600
        var painted = 0

        func waveformStripOfCore() -> (key: UInt64, width: CGFloat, marks: [CGFloat], times: [(CGFloat, String)]) {
            (key, 1920, [700], [(100, "0:20")])
        }

        func waveformPicture(rows: Int, played: Bool, color: NSColor, strong: (Double, Double), dark: Bool) -> CGImage? {
            painted += played ? 1 : 0
            return nil
        }

        func waveformPlaceOfCore() -> WaveformPlace { WaveformPlace(key: key, strip: place, line: 320, speed: 0) }
    }

    private func waveform(_ key: UInt64, height: CGFloat = 64) -> Waveform {
        Waveform(
            key: key, colored: false, spectrogram: nil, size: CGSize(width: 640, height: height), bottom: 200, title: nil,
            titleBottom: 168, overCover: false)
    }

    /// Showing it for the first time drew it, moved it, and drew it again without an end.
    func testItIsDrawnOnceAndWhereItIs() {
        let source = Source()
        let view = WaveformStripView(model: source)
        view.show(waveform(7))
        XCTAssertEqual(source.painted, 1)
        XCTAssertEqual(view.played.strip.position.x, -600)
        source.place = -610
        view.follow(source.waveformPlaceOfCore())
        XCTAssertEqual(source.painted, 1, "it only moves")
        XCTAssertEqual(view.played.strip.position.x, -610)
        XCTAssertEqual(view.ahead.strip.position.x, -930, "its window begins at the line")
    }

    /// The core says where a new strip is before SwiftUI says that there is one. With the old one there, it jumped back.
    func testANewStripComesWithItsPlace() {
        let source = Source()
        let view = WaveformStripView(model: source)
        view.show(waveform(7))
        (source.key, source.place) = (8, -20)
        view.follow(source.waveformPlaceOfCore())
        XCTAssertEqual(source.painted, 2)
        XCTAssertEqual(view.played.strip.position.x, -20)
        view.show(waveform(8))
        XCTAssertEqual(source.painted, 2, "it's drawn already")
        view.show(waveform(8, height: 40))
        XCTAssertEqual(source.painted, 3, "at another size it's another picture")
    }
}
