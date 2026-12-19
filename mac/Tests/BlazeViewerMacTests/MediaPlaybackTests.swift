import AVFoundation
import XCTest
@testable import BlazeViewerMac

final class MediaPlaybackTests: XCTestCase {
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
