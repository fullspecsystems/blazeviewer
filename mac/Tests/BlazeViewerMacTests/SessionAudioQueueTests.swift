import AVFoundation
import XCTest
@testable import BlazeViewerMac

final class SessionAudioQueueTests: XCTestCase {
    @MainActor
    func testOpeningDoesNotDelayTheFirstAudioClockReport() async throws {
        // No stashed input for this ID. The async open will fail without touching
        // a device, which must release preroll as promptly as a successful open.
        let player = SessionAudioPlayer(sessionId: .max, muted: true)
        defer { player.stop() }
        XCTAssertNil(player.pollClock(at: 10))
        for _ in 0..<200 {
            if player.sample().state != 0 { break }
            try await Task.sleep(for: .milliseconds(5))
        }
        XCTAssertEqual(player.pollClock(at: 10.01)?.state, 5)
        XCTAssertNil(player.pollClock(at: 10.20))
        XCTAssertEqual(player.pollClock(at: 10.27)?.state, 5)
    }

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
    /// At twice the speed a second that's heard is two seconds of the film (task #201).
    func testTheSpeedCountsInTheFilmsTime() {
        var clock = SessionAudioTimeline(anchor: 20, speed: 2)
        XCTAssertFalse(clock.append(frames: 1000, rendered: 0, rate: 1000))
        XCTAssertEqual(clock.position(rendered: 500, rate: 1000, latency: 0.1), 20.8, accuracy: 1e-9)
        XCTAssertEqual(clock.position(rendered: 9000, rate: 1000, latency: 0), 22, accuracy: 1e-9)
        XCTAssertTrue(clock.append(frames: 500, rendered: 1200, rate: 1000), "it ran dry")
        XCTAssertEqual(clock.anchor, 22, accuracy: 1e-9)
        XCTAssertEqual(clock.position(rendered: 250, rate: 1000, latency: 0), 22.5, accuracy: 1e-9)
    }

    /// A new speed joins what plays. What was already on its way to the speakers keeps the old one.
    func testANewSpeedIsHeardLater() {
        var clock = SessionAudioTimeline(anchor: 20)
        XCTAssertFalse(clock.append(frames: 750, rendered: 0, rate: 1000))
        // At 300 rendered it's asked for from 400 on, and the stretch has 20 more at the old speed.
        clock.turn(at: 400, after: 420, place: 20.42, speed: 2)
        XCTAssertFalse(clock.append(frames: 250, rendered: 380, rate: 1000))
        let position = { (rendered: Int64) in clock.position(rendered: rendered, rate: 1000, latency: 0.2) }
        XCTAssertEqual(position(300), 20.1, accuracy: 1e-9)
        XCTAssertEqual(position(600), 20.4, accuracy: 1e-9)
        XCTAssertEqual(position(620), 20.42, accuracy: 1e-9)
        XCTAssertEqual(position(720), 20.62, accuracy: 1e-9)
        XCTAssertEqual(position(9000), 20.42 + 2 * 0.23, accuracy: 1e-9, "no further than there's sound")
        XCTAssertEqual(clock.speed(rendered: 619, rate: 1000, latency: 0.2), 1)
        XCTAssertEqual(clock.speed(rendered: 620, rate: 1000, latency: 0.2), 2)
        // Changed again before the first is heard.
        clock.turn(at: 500, after: 500, place: 20.58, speed: 1)
        XCTAssertFalse(clock.append(frames: 250, rendered: 450, rate: 1000))
        XCTAssertEqual(position(700), 20.58, accuracy: 1e-9)
        XCTAssertEqual(position(800), 20.68, accuracy: 1e-9)
        // It ran dry at 750, so the node starts at 0 again. The decoder goes on counting.
        XCTAssertTrue(clock.append(frames: 250, rendered: 900, rate: 1000))
        XCTAssertEqual(clock.before, 750)
        XCTAssertEqual(clock.anchor, 20.83, accuracy: 1e-9)
        clock.turn(at: 100, after: 850, place: 20.93, speed: 4)
        XCTAssertFalse(clock.append(frames: 250, rendered: 50, rate: 1000))
        XCTAssertEqual(clock.position(rendered: 200, rate: 1000, latency: 0), 21.33, accuracy: 1e-9)
    }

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

    /// A song has no picture that says when it's over, and wireless headphones play its last note
    /// a good while after the device has taken it.
    func testASongEndsWhenItsLastNoteWasHeard() {
        var clock = SessionAudioTimeline(anchor: 0)
        XCTAssertTrue(clock.heardAll(rendered: 0, rate: 48_000, latency: 0.2), "nothing to hear")
        XCTAssertFalse(clock.append(frames: 12_000, rendered: 0, rate: 48_000))
        XCTAssertFalse(clock.heardAll(rendered: 12_000, rate: 48_000, latency: 0.2))
        XCTAssertFalse(clock.heardAll(rendered: 21_000, rate: 48_000, latency: 0.2))
        XCTAssertTrue(clock.heardAll(rendered: 21_600, rate: 48_000, latency: 0.2))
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
        // Exercise the same off-thread startup and main-actor handoff as playback.
        let prepared = await Task.detached {
            SessionAudioGraph(rate: 48_000, channels: 2)
        }.value
        let graph = try XCTUnwrap(prepared)
        let engine = graph.engine
        let node = graph.node
        let format = graph.format
        let rate = format.sampleRate
        defer { node.stop(); engine.stop() }
        XCTAssertTrue(engine.isRunning)
        XCTAssertFalse(node.isPlaying)
        XCTAssertEqual(node.volume, 0)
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
        // A paused node doesn't say where it is, and goes on from there afterwards.
        let paused = try rendered()
        node.pause()
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertNil(node.lastRenderTime.flatMap { node.playerTime(forNodeTime: $0) })
        node.play()
        try await Task.sleep(nanoseconds: 60_000_000)
        let resumed = try rendered()
        print("Paused at \(paused), \(resumed) 60 ms after going on")
        XCTAssertGreaterThanOrEqual(resumed, paused)
        XCTAssertLessThan(resumed, paused + 9_600)
        // The engine rests during a long pause, and the node goes on from there, too.
        try await Task.sleep(nanoseconds: 60_000_000)
        try schedule(try rendered())
        node.pause()
        engine.pause()
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertFalse(engine.isRunning)
        XCTAssertNil(node.lastRenderTime.flatMap { node.playerTime(forNodeTime: $0) })
        let start = ContinuousClock.now
        try engine.start()
        print("The engine started in \(ContinuousClock.now - start)")
        node.play()
        try await Task.sleep(nanoseconds: 60_000_000)
        let rested = try rendered()
        print("Rested at \(resumed) or later, \(rested) 60 ms after going on")
        XCTAssertGreaterThanOrEqual(rested, resumed)
        XCTAssertLessThan(rested, resumed + 14_400)
        // The engine stops like this when the output device changes.
        engine.stop()
        XCTAssertNil(node.lastRenderTime.flatMap { node.playerTime(forNodeTime: $0) })
    }
}
