import AVFoundation
import XCTest
@testable import BlazeViewerMac

final class MediaPlaybackTests: XCTestCase {
    func testEndWaitsForTheLastPresentationTimeEvenInDecodeOrder() {
        var tail = VideoPresentationEnd()
        tail.enqueue(pts: 23.96, duration: 0.04)
        tail.enqueue(pts: 23.88, duration: 0.04)
        tail.enqueue(pts: .nan, duration: 0.04)
        XCTAssertFalse(tail.reached(at: 23))
        XCTAssertTrue(tail.reached(at: 24))
        tail = VideoPresentationEnd()
        XCTAssertTrue(tail.reached(at: 0), "no samples left after a seek to the end")
    }

    func testPlaybackButtonPositionsAndNarrowWidths() {
        for width in [260.0, 280, 320, 430, 560, 620] {
            let layout = PlaybackLayout(width: width)
            XCTAssertGreaterThanOrEqual(layout.side, 48)
            XCTAssertLessThanOrEqual(layout.volumeWidth + 24, layout.side)
            XCTAssertLessThanOrEqual(layout.itemOffset + 14, width / 2 - layout.side)
            XCTAssertGreaterThanOrEqual(layout.itemOffset - layout.chapterOffset, 24)
            XCTAssertGreaterThanOrEqual(layout.chapterOffset, 26)
        }
        XCTAssertGreaterThan(PlaybackLayout(width: 430).volumeWidth, 60)
    }

    func testChapterTickSpacingAndPreviewBounds() {
        let marks = [0.0,0.01,1.0,1.01,4.0,10.0].map { MovieChapter(seconds:$0, title:"") }
        XCTAssertEqual(MovieChapters.ticks(marks, duration: 10, width: 200), [20,80])
        XCTAssertEqual(MovieChapters.ticks(marks, duration: 0, width: 200), [])
        XCTAssertEqual(MovieChapters.previewX(pointer: 3, width: 160, track: 400), 0)
        XCTAssertEqual(MovieChapters.previewX(pointer: 180, width: 160, track: 400), 100)
        XCTAssertEqual(MovieChapters.previewX(pointer: 400, width: 160, track: 400), 240)
        XCTAssertEqual(marks[0].label(index: 2), "Chapter 3")
    }

    func testNativeChapterDiscoveryHandlesUnlocalizedMP4() async throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let fixtures = root.appendingPathComponent("crates/blaze-decode/tests/fixtures/video")
        let marks = await MovieChapters.load(AVURLAsset(url: fixtures.appendingPathComponent("chapters.mp4")))
        XCTAssertEqual(marks.map(\.title), ["Opening", "Épilogue"])
        XCTAssertEqual(marks.map(\.seconds), [0, 0.5])
        let plain = await MovieChapters.load(AVURLAsset(url: fixtures.appendingPathComponent("black_then_color.mp4")))
        XCTAssertTrue(plain.isEmpty)
    }

    func testLateAVPlayerPauseCannotReclaimFinishedMovie() {
        XCTAssertNil(NativeVideoPlayer.stateCode(.paused, revealed: false, ended: false))
        XCTAssertEqual(NativeVideoPlayer.stateCode(.paused, revealed: true, ended: false), 3)
        XCTAssertNil(NativeVideoPlayer.stateCode(.paused, revealed: true, ended: true))
        XCTAssertEqual(NativeVideoPlayer.stateCode(.playing, revealed: true, ended: false), 2)
    }

    func testPosterAndUnstartedVideoLeaveOtherPlayersAlone() {
        var state = MediaPlaybackState()
        XCTAssertFalse(state.update(session: 0, playing: false))
        XCTAssertFalse(state.update(session: 1, playing: false))
        XCTAssertFalse(state.update(session: 0, playing: true))
        XCTAssertEqual(state.session, 0)
    }

    func testOnlyPlaybackTransitionsPublishAndPauseKeepsControl() {
        var state = MediaPlaybackState()
        XCTAssertTrue(state.update(session: 1, playing: true))
        XCTAssertFalse(state.update(session: 1, playing: true))
        XCTAssertTrue(state.update(session: 1, playing: false))
        XCTAssertEqual(state.session, 1)
        XCTAssertFalse(state.update(session: 1, playing: false))
        XCTAssertTrue(state.update(session: 1, playing: true))
        XCTAssertTrue(state.update(session: 2, playing: true))
        XCTAssertEqual(state.session, 2)
        XCTAssertTrue(state.update(session: 3, playing: false))
        XCTAssertEqual(state.session, 0)
        XCTAssertFalse(state.update(session: 0, playing: false))
    }

    func testAbsoluteCommandsAreIdempotentAndDelayedCommandsCannotStartAnotherItem() {
        let pause = MediaCommand.pause
        XCTAssertTrue(pause.shouldToggle(session: 2, current: 2, playing: true))
        XCTAssertFalse(pause.shouldToggle(session: 2, current: 2, playing: false))
        XCTAssertFalse(MediaCommand.play.shouldToggle(session: 2, current: 2, playing: true))
        XCTAssertTrue(MediaCommand.play.shouldToggle(session: 2, current: 2, playing: false))
        for playing in [false, true] {
            XCTAssertTrue(MediaCommand.toggle.shouldToggle(session: 2, current: 2, playing: playing))
            XCTAssertFalse(MediaCommand.toggle.shouldToggle(session: 2, current: 3, playing: playing))
            XCTAssertFalse(MediaCommand.toggle.shouldToggle(session: 2, current: 0, playing: playing))
        }
    }
}
