import AVFoundation
import Photos
import XCTest

@testable import BlazeViewerMac

/// The sound of a video as Photos hands it over, for the speech engine.
final class LibrarySoundTests: XCTestCase {
    private let film = AVURLAsset(
        url: URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../crates/blaze-decode/tests/fixtures/video/color_with_tone.mp4").standardized)

    private func samples(_ data: Data) -> [Float] {
        data.withUnsafeBytes { Array($0.bindMemory(to: Float.self)) }
    }

    /// A millisecond. Apple's reader brings a sample less now and then when it changes the rate (7,999 for 8,000, once in
    /// ten on a busy Mac). The transcript only takes a piece for the end when a tenth of a second is missing.
    private let hair = 16.0

    private func loudness(_ sound: ArraySlice<Float>) -> Float {
        (sound.reduce(0) { $0 + $1 * $1 } / Float(max(sound.count, 1))).squareRoot()
    }

    func testAPieceIsAsLongAsItShouldBe() throws {
        let sound = try LibrarySound(film)
        XCTAssertGreaterThan(sound.seconds, 0.9)
        let all = samples(try sound.read(from: 0, length: sound.seconds))
        XCTAssertEqual(Double(all.count), sound.seconds * 16_000, accuracy: 1_600)
        XCTAssertGreaterThan(loudness(all[4_000..<12_000]), 0.01)
        XCTAssertEqual(Double(samples(try sound.read(from: 0.5, length: 0.4)).count), 6_400, accuracy: hair)
        XCTAssertTrue(try sound.read(from: sound.seconds + 1, length: 5).isEmpty)
        let end = samples(try sound.read(from: sound.seconds - 0.25, length: 5))
        XCTAssertLessThanOrEqual(end.count, 4_800)
    }

    /// One in slow motion comes in pieces, some of them stretched.
    func testAVideoMadeOfPieces() async throws {
        let from = try await film.loadTracks(withMediaType: .audio)[0]
        let made = AVMutableComposition()
        let track = try XCTUnwrap(made.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid))
        let half = CMTimeRange(start: .zero, duration: CMTime(value: 1, timescale: 2))
        try track.insertTimeRange(half, of: from, at: .zero)
        track.insertEmptyTimeRange(CMTimeRange(start: half.end, duration: half.duration))
        try track.insertTimeRange(half, of: from, at: CMTime(value: 1, timescale: 1))
        track.scaleTimeRange(CMTimeRange(start: CMTime(value: 1, timescale: 1), duration: half.duration), toDuration: CMTime(value: 1, timescale: 1))
        let asset = made
        let sound = try LibrarySound(asset)
        XCTAssertEqual(sound.seconds, 2, accuracy: 0.05)
        let all = samples(try sound.read(from: 0, length: 2))
        XCTAssertGreaterThan(loudness(all[2_000..<6_000]), 0.01)
        XCTAssertLessThan(loudness(all[10_000..<14_000]), 0.001)
        XCTAssertGreaterThan(loudness(all[20_000..<28_000]), 0.01)
        // Wherever a piece begins, the tone comes back after one second.
        for from in [0.5, 0.75, 0.9] {
            let piece = samples(try sound.read(from: from, length: 0.6))
            let back = try XCTUnwrap(piece.indices.first { $0 > 1_600 || from > 0.6 ? abs(piece[$0]) > 0.01 : false })
            XCTAssertEqual(from + Double(back) / 16_000, 1, accuracy: 0.02)
        }
    }

    func testICloudIsOnlyBlamedWhenPhotosSaysSo() {
        let network = NSError(domain: PHPhotosErrorDomain, code: PHPhotosError.networkAccessRequired.rawValue)
        for info in [[PHImageResultIsInCloudKey: true], [PHImageErrorKey: network]] as [[AnyHashable: Any]] {
            XCTAssertEqual(LibrarySound.reason(info, asked: false).code, LibrarySound.inCloud)
            // With the network allowed, that's no reason any more.
            XCTAssertNotEqual(LibrarySound.reason(info, asked: true).code, LibrarySound.inCloud)
        }
        let other = NSError(domain: "x", code: 2, userInfo: [NSLocalizedDescriptionKey: "It's damaged."])
        let said = LibrarySound.reason([PHImageErrorKey: other, PHImageResultIsInCloudKey: false], asked: false)
        XCTAssertEqual(said.localizedDescription, "Photos didn't hand over this video: It's damaged.")
        XCTAssertNotEqual(said.code, LibrarySound.inCloud)
        let nothing = LibrarySound.reason(nil, asked: false).localizedDescription
        XCTAssertEqual(nothing, "Photos didn't hand over this video")
    }

    /// Photos streams from an address of its own, which it answers itself.
    func testAStreamIsReadInPieces() throws {
        let loader = ArchiveVideoLoader(data: try Data(contentsOf: film.url), name: "film.mp4")
        let sound = try LibrarySound(loader.makeAsset())
        XCTAssertGreaterThan(sound.seconds, 0.9)
        let work = sound.read(from: 0.25, length: 0.5)
        XCTAssertTrue(work.wait(10))
        let piece = samples(try XCTUnwrap(try work.result() as? Data))
        XCTAssertEqual(Double(piece.count), 8_000, accuracy: hair)
        XCTAssertGreaterThan(loudness(piece[1_000..<7_000]), 0.01)
        XCTAssertGreaterThan(work.signs, 0)
    }

    /// iCloud may never send anything. Nobody has to wait for that.
    func testWhoeverWaitsCanLeave() {
        let silent = PretendStream.item("/stuck.mov", again: false).asset
        let asset = Unchecked(value: silent)
        let work = LibraryWork { _ in try LibrarySound(asset.value) }
        XCTAssertFalse(work.wait(0.2))
        let left = expectation(description: "left")
        work.whenLeft { left.fulfill() }
        work.leave()
        wait(for: [left], timeout: 1)
        XCTAssertTrue(work.isLeft)
        let late = expectation(description: "late")
        work.whenLeft { late.fulfill() }
        wait(for: [late], timeout: 1)
    }

    private struct Unchecked<T>: @unchecked Sendable { let value: T }

    func testOneWithoutSoundSaysSo() {
        let silent = AVURLAsset(
            url: film.url.deletingLastPathComponent().appendingPathComponent("does-not-exist.mp4"))
        XCTAssertThrowsError(try LibrarySound(silent)) {
            XCTAssertEqual($0.localizedDescription, "This video has no sound")
        }
    }
}
