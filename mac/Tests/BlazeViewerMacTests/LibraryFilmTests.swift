import AVFoundation
import XCTest

@testable import BlazeViewerMac

/// A video from iCloud sometimes never shows a picture, without an error. The second try usually
/// plays.
final class LibraryFilmTests: XCTestCase {
    private let start = SuspendingClock.now

    /// What `wait` says at each second, until it says something else than to go on waiting.
    private func ends(
        _ wait: FirstPictureWait, visible: (Int) -> Bool = { _ in true },
        loaded: (Int) -> Double = { _ in 0 }
    ) -> (at: Int, FirstPictureWait.Next)? {
        var wait = wait
        for second in 0..<200 {
            let sign = FirstPictureWait.Sign(ready: true, loaded: loaded(second))
            let next = wait.next(sign, visible: visible(second), at: start + .seconds(second))
            if next != .wait { return (second, next) }
        }
        return nil
    }

    func testSilenceAsksOnceMoreAndThenGivesUp() {
        let first = ends(FirstPictureWait(again: false, at: start))
        XCTAssertEqual(first?.at, 10)
        XCTAssertEqual(first?.1, .askAgain)
        let second = ends(FirstPictureWait(again: true, at: start))
        XCTAssertEqual(second?.at, 20)
        XCTAssertEqual(second?.1, .giveUp)
    }

    func testASlowConnectionIsntCutOff() {
        XCTAssertNil(ends(FirstPictureWait(again: false, at: start), loaded: { Double($0 / 9) }))
        let stops = ends(FirstPictureWait(again: false, at: start), loaded: { Double(min($0, 40)) })
        XCTAssertEqual(stops?.at, 50)
    }

    func testAFailureSaysWhatItWasAbout() {
        let late = NSError(
            domain: NSURLErrorDomain, code: NSURLErrorTimedOut,
            userInfo: [NSLocalizedDescriptionKey: "The request timed out."])
        XCTAssertEqual(
            NativeVideoPlayer.failure(late, streamed: true),
            "Couldn’t play this video: The request timed out.")
        XCTAssertEqual(NativeVideoPlayer.failure(nil, streamed: true), "Couldn’t play this video")
        XCTAssertEqual(
            NativeVideoPlayer.failure(late, streamed: false), "The request timed out.")
    }

    /// A window nobody sees may never get a picture.
    func testAWindowOutOfSightWaits() {
        XCTAssertNil(ends(FirstPictureWait(again: false, at: start), visible: { _ in false }))
        let back = ends(FirstPictureWait(again: true, at: start), visible: { $0 > 60 })
        XCTAssertEqual(back?.at, 80)
    }
}
