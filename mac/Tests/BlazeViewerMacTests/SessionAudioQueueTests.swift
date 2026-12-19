import AVFoundation
import XCTest
@testable import BlazeViewerMac

final class SessionAudioQueueTests: XCTestCase {
    func testFlushedReadsAndBuffersCannotReleaseANewGenerationsSlots() throws {
        var queue = SessionAudioQueue()
        for _ in 0..<100 {
            let old = try XCTUnwrap(queue.reserve())
            XCTAssertEqual(queue.reserve(), old)
            XCTAssertEqual(queue.reserve(), old)
            XCTAssertNil(queue.reserve())
            queue.flush()
            XCTAssertTrue(queue.isEmpty)

            // node.stop() schedules completions after the seek has emptied the queue.
            // Decoder reads from the old position can also cross the reset.
            XCTAssertFalse(queue.complete(old))
            let current = try XCTUnwrap(queue.reserve())
            XCTAssertNotEqual(old, current)
            XCTAssertFalse(queue.complete(old))
            XCTAssertEqual(queue.reserve(), current)
            XCTAssertEqual(queue.reserve(), current)
            XCTAssertFalse(queue.complete(old))
            XCTAssertNil(queue.reserve())
            XCTAssertTrue(queue.complete(current))
            XCTAssertEqual(queue.reserve(), current)
            XCTAssertNil(queue.reserve())
            for _ in 0..<3 { XCTAssertTrue(queue.complete(current)) }
            XCTAssertTrue(queue.isEmpty)
        }
    }
}

final class SessionAudioTimelineTests: XCTestCase {
    func testDeviceSilenceIsNotMovieTime() {
        var clock = SessionAudioTimeline(anchor: 20)
        XCTAssertTrue(clock.needsBuffer)
        XCTAssertEqual(clock.position(rendered: 24_000, rate: 48_000, latency: 0), 20)
        XCTAssertFalse(clock.append(frames: 12_000, rendered: 0, rate: 48_000))
        XCTAssertFalse(clock.needsBuffer)
        // With only 250 ms scheduled, the real player still reported 843 ms.
        XCTAssertEqual(clock.position(rendered: 40_448, rate: 48_000, latency: 0), 20.25)
        XCTAssertTrue(clock.append(frames: 12_000, rendered: 40_448, rate: 48_000))
        XCTAssertEqual(clock.position(rendered: 3_840, rate: 48_000, latency: 0.01), 20.32, accuracy: 0.0001)
        XCTAssertTrue(clock.append(frames: 12_000, rendered: 50_000, rate: 48_000))
        XCTAssertEqual(clock.position(rendered: 0, rate: 48_000, latency: 0.02), 20.5)
    }

    func testContiguousRefillsKeepTheOriginalAnchor() {
        var clock = SessionAudioTimeline(anchor: 30)
        for i in 0..<4000 {
            XCTAssertFalse(clock.append(frames: 12_000, rendered: Int64(i) * 12_000, rate: 48_000))
        }
        XCTAssertEqual(clock.position(rendered: 48_000_000, rate: 48_000, latency: 0.01),
                       1029.99, accuracy: 0.0001)
    }
}

/// Run with PB_AUDIO_DEVICE_TEST=1 on a Mac with a working audio output. The generated PCM
/// is all zero and the node itself is muted. No system audio settings change.
final class SessionAudioDeviceTests: XCTestCase {
    @MainActor
    func testEmptyNodeDoesNotAdvanceMediaThroughSilence() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["PB_AUDIO_DEVICE_TEST"] == "1")
        let engine = AVAudioEngine()
        let node = AVAudioPlayerNode()
        let rate = 48_000.0
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: rate, channels: 2))
        engine.attach(node)
        engine.connect(node, to: engine.mainMixerNode, format: format)
        try engine.start()
        defer { node.stop(); engine.stop() }
        node.volume = 0
        var timeline = SessionAudioTimeline(anchor: 0)
        func rendered() throws -> Int64 {
            let time = try XCTUnwrap(node.lastRenderTime)
            return try XCTUnwrap(node.playerTime(forNodeTime: time)).sampleTime
        }
        func schedule(_ rendered: Int64) throws {
            let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 12_000))
            buffer.frameLength = buffer.frameCapacity
            let channels = try XCTUnwrap(buffer.floatChannelData)
            for c in 0..<2 { channels[c].initialize(repeating: 0, count: 12_000) }
            if timeline.append(frames: 12_000, rendered: rendered, rate: rate) { node.stop() }
            node.scheduleBuffer(buffer)
            if !node.isPlaying { node.play() }
        }
        try schedule(0)
        // Force the real node to run out of PCM. Its time keeps advancing after 250 ms.
        try await Task.sleep(nanoseconds: 850_000_000)
        let starved = try rendered()
        let before = timeline.position(rendered: starved, rate: rate, latency: 0)
        XCTAssertGreaterThan(starved, 24_000, "device did not exercise advancing silence")
        XCTAssertEqual(before, 0.25, accuracy: 0.001)
        try schedule(starved)
        try await Task.sleep(nanoseconds: 100_000_000)
        let after = timeline.position(rendered: try rendered(), rate: rate, latency: 0)
        print("Device time \(Double(starved) / rate)s, media before refill \(before)s, after \(after)s")
        XCTAssertGreaterThan(after, before)
        XCTAssertLessThan(after, 0.5)
    }
}
