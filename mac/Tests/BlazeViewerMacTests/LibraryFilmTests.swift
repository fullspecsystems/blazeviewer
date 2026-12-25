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

    func testASlideshowAsksAgainSooner() {
        let first = ends(FirstPictureWait(again: false, hurried: true, at: start))
        XCTAssertEqual(first?.at, 3)
        XCTAssertEqual(first?.1, .askAgain)
    }

    /// The next slide's film: one that never comes is asked for again, once, before anyone sees it.
    @MainActor
    func testTheNextFilmIsAskedForAgainWhenNothingComes() async throws {
        var asked: [Bool] = []
        let ahead = FilmAhead(id: "a", motion: false, mayDownload: true) { again, answer in
            asked.append(again)
            answer(.video(PretendStream.item("stuck.mov", again: again), nil))
            return nil
        }
        XCTAssertEqual(asked, [false])
        for _ in 0..<60 where asked.count < 2 { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(asked, [false, true])
        guard case .here(.video(let item, let player), again: true) = ahead.handOver(mayDownload: true) else {
            return XCTFail("the second one is here")
        }
        XCTAssertTrue(player?.currentItem === item, "it's loading already")
        guard case .none = ahead.handOver(mayDownload: true) else { return XCTFail("only once") }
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

    /// A photo set to Loop or Bounce, from memory, the way Photos hands it over.
    func testARepeatedFilmGoesOnForAnHourAndKeepsItsPicture() async throws {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let bytes = try Data(contentsOf: root.appendingPathComponent("scripts/hdr/pq-motion.mp4"))
        let loader = ArchiveVideoLoader(data: bytes, name: "film.mp4")
        defer { withExtendedLifetime(loader) {} }
        let film = loader.makeAsset()
        let tracks = try await film.loadTracks(withMediaType: .video)
        let track = try XCTUnwrap(tracks.first)
        let once = try await track.load(.timeRange).duration.seconds

        let whole = try await RepeatedFilm.make(of: film)
        let parts = try await whole.load(.tracks)
        XCTAssertEqual(parts.map(\.mediaType), [.video], "Photos plays these without sound")
        let lasts = try await whole.load(.duration).seconds
        XCTAssertEqual(lasts, 3600, accuracy: once)
        let decodable = try await parts[0].load(.isDecodable)
        XCTAssertTrue(decodable, "or the player would hand it over to FFmpeg")

        // The same picture each time around, also in the last one.
        let frames = AVAssetImageGenerator(asset: whole)
        frames.requestedTimeToleranceBefore = .zero
        frames.requestedTimeToleranceAfter = .zero
        frames.maximumSize = CGSize(width: 32, height: 32)
        func frame(_ seconds: Double) async throws -> Data {
            let at = CMTime(seconds: seconds, preferredTimescale: 90000)
            let picture = try await frames.image(at: at).image
            return try XCTUnwrap(picture.dataProvider?.data) as Data
        }
        let first = try await frame(once * 0.25)
        let later = try await frame(once * 0.75)
        XCTAssertNotEqual(first, later)
        for round in [1.0, 2.0, (lasts / once).rounded() - 1] {
            let again = try await frame(once * (round + 0.25))
            XCTAssertEqual(again, first, "round \(round)")
        }
    }

    /// Low Data Mode came on, or someone pressed P after an hour, since the film was asked for.
    @MainActor
    func testAFilmAskedForOnOtherTermsIsAskedForAgain() {
        for (asked, now) in [(true, false), (false, true)] {
            let nothing = FilmAhead(id: "a", motion: false, mayDownload: asked) { _, answer in
                answer(.nothing(nil))
                return nil
            }
            guard case .none = nothing.handOver(mayDownload: now) else {
                return XCTFail("that answer was for other terms")
            }
            let here = FilmAhead(id: "a", motion: false, mayDownload: asked) { _, answer in
                answer(.video(AVPlayerItem(url: URL(fileURLWithPath: "/nowhere.mov")), nil))
                return nil
            }
            switch here.handOver(mayDownload: now) {
            case .here: XCTAssertTrue(now, "it may still be coming from iCloud")
            default: XCTAssertFalse(now, "it's as good as ever")
            }
        }
    }
}
