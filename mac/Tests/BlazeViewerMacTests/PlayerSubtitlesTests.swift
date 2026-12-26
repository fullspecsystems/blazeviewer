import AVFoundation
import XCTest

@testable import BlazeViewerMac

/// Which of a film's own subtitles Apple's player may draw while Blaze's are off.
final class PlayerSubtitlesTests: XCTestCase {
    func testOnlySignsInTheSpokenLanguage() async throws {
        let film = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../crates/blaze-decode/tests/fixtures/video/multitrack.mp4")
        let group = try await AVURLAsset(url: film.standardized).loadMediaSelectionGroup(for: .legible)
        let texts = try XCTUnwrap(group)
        XCTAssertGreaterThan(texts.options.count, 1)
        let signs = NativeVideoPlayer.signs(in: texts, for: "en-US")
        XCTAssertEqual(signs?.hasMediaCharacteristic(.containsOnlyForcedSubtitles), true)
        XCTAssertEqual(signs?.locale?.language.languageCode, "en")
        XCTAssertNil(NativeVideoPlayer.signs(in: texts, for: "ja"))
        XCTAssertNil(NativeVideoPlayer.signs(in: texts, for: nil))
    }
}
