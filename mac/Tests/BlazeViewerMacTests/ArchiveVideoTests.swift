import AVFoundation
import XCTest
@testable import BlazeViewerMac

final class ArchiveVideoTests: XCTestCase {
    func testArchiveFrameLoadsFromMemoryWithoutExtractingTheEntry() async throws {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let bytes = try Data(contentsOf: root.appendingPathComponent("scripts/hdr/pq-motion.mp4"))
        let fm = FileManager.default
        let dir = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try fm.createDirectory(at: dir, withIntermediateDirectories: false)
        defer { try? fm.removeItem(at: dir) }

        let loader = ArchiveVideoLoader(data: bytes, name: dir.appendingPathComponent("clip.mp4").path)
        defer { withExtendedLifetime(loader) {} }
        let asset = loader.makeAsset()
        XCTAssertEqual(asset.url.scheme, "pbarchive")
        XCTAssertFalse(asset.url.isFileURL)
        XCTAssertFalse(asset.url.path.contains(dir.lastPathComponent))
        XCTAssertTrue(asset.resourceLoader.delegate === loader)
        let duration = try await asset.load(.duration)
        let generator = AVAssetImageGenerator(asset: asset)
        // Exercise a seek and a rewind through the same AVAsset used for playback.
        for time in [CMTimeMultiplyByFloat64(duration, multiplier: 0.6), .zero] {
            let frame = try await generator.image(at: time)
            XCTAssertGreaterThan(frame.image.width, 0)
            XCTAssertTrue(try fm.contentsOfDirectory(atPath: dir.path).isEmpty)
        }
    }
}
