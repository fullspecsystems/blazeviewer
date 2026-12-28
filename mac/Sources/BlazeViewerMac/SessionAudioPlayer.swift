import AVFoundation
import AppKit
import BlazeCatch
import BlazeMacFfi
import BlazeSeek

/// Exclusive owner of the Rust session-audio decoder pointer (plan §7/1E). Every
/// decoder operation — open, read, seek, free — runs on `queue`, a dedicated
/// serial feeder queue, so there is never a concurrent read and seek and the
/// pointer **never touches the main actor** (R5: heavy TrueHD/seek/refill work off
/// the UI + pump). swift-bridge 0.1.59 can't return an owned opaque type, so the
/// Rust side hands out a raw `usize`; this class is its sole owner and frees it
/// **exactly once** in `deinit`.
///
/// Callbacks are delivered back on the main actor in FIFO order (one
/// `DispatchQueue.main.async` per result), so buffers schedule in decode order.
final class OwnedAudioDecoder: @unchecked Sendable {
    #if BLAZE_AV_SYNC_QA
    private var testReads = 0  // serial feeder queue only
    #endif
    /// The serial feeder queue that owns `ptr`. `userInitiated` — audio refill is
    /// latency-sensitive, but it is off the main thread.
    private let queue = DispatchQueue(
        label: "ca.fullspec.blazeviewer.session-audio", qos: .userInitiated)
    /// Nonzero once opened; `0` = unopened / open failed. Touched **only** on `queue`
    /// (and in `deinit`, when no other reference — hence no queue work — remains).
    private var ptr: UInt = 0

    /// Build the output graph on the same feeder as the decoder. Even with
    /// warm input, attaching the mixer and starting the device can take 30–40 ms.
    /// Hand both the running graph and the actual stream index to the main actor.
    func open(sessionId: UInt64, then: @escaping @MainActor @Sendable (SessionAudioGraph?, Int, Double) -> Void) {
        queue.async { [weak self] in
            guard let self else { return }
            let p = open_stashed_session_audio(sessionId)
            self.ptr = p
            guard p != 0 else {
                DispatchQueue.main.async { then(nil, -1, 0) }
                return
            }
            let stream = Int(session_audio_stream_index(p))
            let graph = SessionAudioGraph(rate: session_audio_rate(p), channels: session_audio_channels(p))
            let length = session_audio_length(p)
            DispatchQueue.main.async { then(graph, stream, length) }
        }
    }

    /// Switch the decoder to container audio stream `track` (task #99), off the
    /// main actor and serialized behind any in-flight read/seek. The Rust side
    /// re-opens **in place**: `ok == false` means the old decoder is untouched and
    /// still primed. Either way `then` reports the post-call `(ok, rate, channels,
    /// stream)` — on refusal those are the OLD track's facts (still true), on
    /// success the NEW track's (rate/channels can differ; the caller must rebuild
    /// its format — the switch-as-rebuffer transaction owns that).
    func setTrack(_ track: Int, then: @escaping @Sendable (Bool, UInt32, UInt32, Int) -> Void) {
        queue.async { [weak self] in
            guard let self, self.ptr != 0, track >= 0 else {
                DispatchQueue.main.async { then(false, 0, 0, -1) }
                return
            }
            let ok = session_audio_set_track(self.ptr, UInt(track))
            let rate = session_audio_rate(self.ptr)
            let channels = session_audio_channels(self.ptr)
            let stream = Int(session_audio_stream_index(self.ptr))
            DispatchQueue.main.async { then(ok, rate, channels, stream) }
        }
    }

    /// Decode up to `maxFrames` interleaved f32 frames plus the post-read stream
    /// state (`0` Ok, `1` Eof, `2` Failed — R12), delivered together on the main
    /// actor. The `RustVec` is copied into a Swift array on `queue` and freed there.
    func read(_ maxFrames: UInt32, then: @escaping @Sendable ([Float], UInt8) -> Void) {
        queue.async { [weak self] in
            guard let self, self.ptr != 0 else {
                DispatchQueue.main.async { then([], 2) }
                return
            }
            #if BLAZE_AV_SYNC_QA
            // Outlast the 750 ms lookahead on the feeder queue, with video still running.
            self.testReads += 1
            let speeds = ProcessInfo.processInfo.environment["PB_QA_SPEEDS"] != nil
            if self.testReads == 14, !speeds { Thread.sleep(forTimeInterval: 1.35) }
            #endif
            let rv = session_audio_read(self.ptr, maxFrames)
            let n = Int(rv.len())
            let samples =
                n > 0 ? Array(UnsafeBufferPointer(start: rv.as_ptr(), count: n)) : []
            let state = session_audio_state(self.ptr)
            DispatchQueue.main.async { then(samples, state) }
        }
    }

    /// Seek off the main actor; `then` gets the new clock anchor (seconds) — the
    /// host's post-seek scheduling epoch.
    func seek(_ seconds: Double, then: @escaping @Sendable (Double) -> Void) {
        queue.async { [weak self] in
            guard let self, self.ptr != 0 else {
                DispatchQueue.main.async { then(seconds) }
                return
            }
            let anchor = session_audio_seek(self.ptr, seconds)
            DispatchQueue.main.async { then(anchor) }
        }
    }

    /// Play at `speed` from `heard` on; `then` gets the exact place, as after a seek.
    func setSpeed(_ speed: Float, from heard: Double, then: @escaping @Sendable (Double) -> Void) {
        queue.async { [weak self] in
            guard let self, self.ptr != 0 else {
                DispatchQueue.main.async { then(heard) }
                return
            }
            let anchor = session_audio_set_speed(self.ptr, speed, heard)
            DispatchQueue.main.async { then(anchor) }
        }
    }

    /// Go on at `speed` without a seam, after the frame `at` of all that was read since the last seek.
    /// `then` gets how many of those frames still have the old speed, and the place after them, or
    /// `nil` if `at` is too long ago. `instead` takes back the last turn.
    func turn(
        _ speed: Float, at: Int64, instead: Bool, then: @escaping @Sendable ((after: Int64, place: Double)?) -> Void
    ) {
        queue.async { [weak self] in
            guard let self, self.ptr != 0 else {
                DispatchQueue.main.async { then(nil) }
                return
            }
            let said = session_audio_turn(self.ptr, speed, at, instead)
            let turn = said.len() == 2 ? (after: Int64(said[0]), place: said[1]) : nil
            DispatchQueue.main.async { then(turn) }
        }
    }

    /// Start an engine that rested. That can take a while, above all with Bluetooth headphones.
    func start(_ graph: SessionAudioGraph, then: @escaping @MainActor @Sendable () -> Void) {
        queue.async {
            _ = BlazeCatchException { try? graph.engine.start() }
            DispatchQueue.main.async { then() }
        }
    }

    deinit {
        // Free exactly once, on the feeder queue (libav requires external
        // synchronization; the pointer must never be touched off `queue`). By the
        // time `deinit` runs, refcount is 0 → no read/seek closure (all `[weak
        // self]`) can still reference `ptr`, and any in-flight one already ran to
        // completion before the last reference dropped. Capturing `ptr` by value
        // into the free closure races nothing.
        let p = ptr
        guard p != 0 else { return }
        let q = queue
        q.async { session_audio_free(p) }
    }
}

/// Single ownership transfer. The feeder constructs and starts a silent graph,
/// then relinquishes it to the main actor. No buffers are scheduled or observers
/// registered until the receiving player accepts it. A cancelled open can simply
/// drop the graph. AVFoundation stops the engine on deallocation.
final class SessionAudioGraph: @unchecked Sendable {
    let engine = AVAudioEngine()
    let node = AVAudioPlayerNode()
    let format: AVAudioFormat

    init?(rate: UInt32, channels: UInt32) {
        dispatchPrecondition(condition: .notOnQueue(.main))
        guard rate > 0, channels > 0, channels <= 2,
            let format = AVAudioFormat(
                standardFormatWithSampleRate: Double(rate),
                channels: AVAudioChannelCount(channels))
        else { return nil }
        self.format = format
        // A device in flux or format refusal can raise an Objective-C exception.
        let error = BlazeCatchException { [engine, node] in
            node.volume = 0
            engine.attach(node)
            engine.connect(node, to: engine.mainMixerNode, format: format)
            try? engine.start()
        }
        guard error == nil, engine.isRunning else { return nil }
    }
}

/// The **session-video audio sink** (task #84 plan §7): plays the audio track of a
/// session-backed (FFmpeg) video — the containers `AVPlayer` can't open, so there
/// is no system player to lean on. The Rust side owns demux/decode behind an
/// [`OwnedAudioDecoder`] driven on its own feeder queue (plan §7/1E — no longer on
/// `@MainActor`); this class owns the `AVAudioEngine` + `AVAudioPlayerNode` output
/// and the **played-position clock**, on the main actor.
///
/// Streaming, constant-memory: ~250 ms `AVAudioPCMBuffer`s are decoded off-main and
/// scheduled on the player node, topped up from each buffer's completion callback
/// (plus a pump-driven belt-and-suspenders top-up). The engine converts the
/// source's native rate to the device; the Rust decoder caps channels at stereo
/// (5.1/7.1 folds down there), because the engine graph only reliably takes
/// mono/stereo **standard** (deinterleaved) formats — an interleaved or 6-channel
/// connect throws an NSException (the owner's MKV crash, 2026-07-12).
///
/// Open is now **asynchronous** (off the main actor): until it completes the clock
/// reports `Opening`; an open/graph failure reports `Failed` and playback degrades
/// to silent. Every AVAudioEngine call that can throw an *Objective-C* exception
/// (connect, start, play, scheduleBuffer — Swift `catch` can't see those) runs
/// inside the `BlazeCatchException` shim.
///
/// The clock counts PCM rendered minus the output's presentation latency. A player
/// node also counts silence if its queue empties. SessionAudioTimeline caps the
/// clock at the last supplied frame and reanchors on refill. The core samples
/// this position about four times per second from CoreModel.pump().
@MainActor
final class SessionAudioPlayer {
    /// Identity from the core; a command/sample for a different session is ignored
    /// core-side, so this only needs to ride along.
    let sessionId: UInt64

    private var graph: SessionAudioGraph?
    private let decoder = OwnedAudioDecoder()

    /// Built once open lands (the source rate/channels aren't known until then).
    private var format: AVAudioFormat?
    private var rate: Double = 0
    private var channels: UInt32 = 0

    private var timeline = SessionAudioTimeline(anchor: 0)
    /// The playback speed (task #201).
    private var speed: Float = 1
    /// Sound at a new speed is on its way, to replace what waits (see `turn`).
    private var turning = false
    private var (latencyAsked, lastLatency) = (0.0, 0.0)
    /// How often it came too late.
    private var late = 0
    /// It's here, and goes into the node with the next buffer: at which frame, and what the decoder said.
    private var turn: (at: Int64, after: Int64, place: Double, speed: Float)?
    /// The node was told a time for a buffer, so it needs one for each from then on.
    private var timed = false
    private var lookahead = SessionAudioQueue()
    /// The decoder is drained; when the last buffer completes the clock reports Ended.
    private var sourceDrained = false
    /// A transient decoder stall is in progress (slow network read, plan 1G): reads
    /// come back empty but it is NOT end-of-stream, so the clock reports Buffering and
    /// the pump keeps retrying until a chunk lands (or the decoder gives up → Failed).
    private var rebuffering = false
    private var paused = true
    private var failed = false
    /// It failed because this Mac has nothing to hear it on. The file is fine.
    private var noOutput = false
    /// The decoder opened and the engine is running — until then the clock is Opening.
    private var opened: Bool { graph != nil }
    private var muted: Bool
    private var gain: Float
    /// An audio file, not a film's sound (task #179). There's no picture to say when it's over, so it
    /// ends when its last sample has been heard.
    private let isSong: Bool
    /// A song's, in seconds, once it's open. 0 when it doesn't say.
    private(set) var length: Double = 0
    /// It came to its end with something left that can't be played.
    private(set) var endedEarly = false
    /// How far the node had come when it was last asked. It doesn't say while it's paused, nor once
    /// the engine has stopped because the output device changed.
    private var lastRendered: Int64?
    /// Bumped on every seek; a read/seek completion from an older generation is
    /// dropped (post-seek staleness — never schedule superseded audio).
    private var seekGen: UInt64 { lookahead.generation }
    /// A seek requested before open completed — applied once the decoder is up.
    private var pendingSeek: Double?
    /// The container audio stream actually playing (`nil` until open lands, or no
    /// audio). Seeded from the open result, updated by a committed track switch —
    /// the picker's tick reads this (`CoreModel.resolveActiveAudioRow`), so it
    /// reports what you are *hearing*, never what was requested (task #99).
    private(set) var activeAudioStream: Int?
    /// A track switch is in flight (the switch-as-rebuffer transaction,
    /// macos-video-smoothness §2): `sample()` reports **Buffering at the captured
    /// playhead** — the core's rebuffer machinery applies no clock corrections in
    /// that state, so the video keeps playing on its monotonic clock and re-syncs
    /// when the switched audio returns near the playhead.
    private var switching = false
    /// The authoritative playhead captured when the switch began — the frozen
    /// position `sample()` reports while `switching` (after `node.stop()` the
    /// player time collapses, so the live reading would lie).
    private var switchPlayhead: Double = 0
    /// An engine that runs keeps the Mac awake, even with nothing to play. So it rests soon after a pause
    /// and after the end.
    private var rest: Task<Void, Never>?
    private var resting = false
    private var waking = false
    static let restAfter = Duration.seconds(3)
    /// Observers that reprime the engine after it stops out from under us (plan 1G):
    /// an output-device / format change (`AVAudioEngineConfigurationChange` — the
    /// engine stops and MUST be restarted) and a sleep/wake. Removed on stop/deinit.
    private var configObs: NSObjectProtocol?
    private var wakeObs: NSObjectProtocol?

    /// ~250 ms per buffer, 3 in flight → ~750 ms of scheduled lookahead. (Tunable
    /// against corpus/seek data per the plan; not hard-locked here.)
    private var chunkFrames: UInt32 { rate > 0 ? UInt32(rate / 4) : 4800 }

    /// Kicks off the decoder open **off the main actor** and returns immediately.
    /// The clock reports `Opening` until `finishOpen` lands; a no-audio / open /
    /// graph failure reports `Failed` and the session plays silently on its
    /// monotonic clock. (No longer a failable init — failure is async.)
    init(sessionId: UInt64, muted: Bool, gain: Float = 1, isSong: Bool = false) {
        self.gain = gain
        self.isSong = isSong
        self.sessionId = sessionId
        self.muted = muted
        decoder.open(sessionId: sessionId) { [weak self] graph, stream, length in
            self?.length = length
            self?.finishOpen(graph: graph, stream: stream)
        }
    }

    /// Install the running graph on the main actor. A stop, mute, volume change
    /// or seek during preparation must win over the original play request.
    private func finishOpen(graph: SessionAudioGraph?, stream: Int) {
        guard !failed else { return }
        guard let graph, graph.engine.isRunning else {
            failed = true
            noOutput = stream >= 0
            return
        }
        self.graph = graph
        format = graph.format
        rate = graph.format.sampleRate
        channels = graph.format.channelCount
        graph.node.volume = muted ? 0 : gain
        activeAudioStream = stream >= 0 ? stream : nil // seed the picker's tick (#99)
        #if BLAZE_AV_SYNC_QA
        graph.record()
        #endif
        if isSong, ProcessInfo.processInfo.environment["PB_AUDIO_TRACE"] == "1" {
            Self.traceSound(of: graph)
        }
        // Reprime when the engine stops out from under us (plan 1G): AVFoundation
        // stops the engine on an output-device / format change, and audio hardware
        // re-inits across sleep/wake. Both restart + re-anchor via `repriming`.
        configObs = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: graph.engine, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.reprimeAudio(reason: "device/format change") }
        }
        wakeObs = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.reprimeAudio(reason: "wake") }
        }
        if speed != 1 { decoder.setSpeed(speed, from: 0) { _ in } }  // before the first read
        restartTimeline(at: 0)
        // A seek issued during the open gap wins over a plain fill.
        if let target = pendingSeek {
            pendingSeek = nil
            applySeek(target)
            return
        }
        topUp()  // The first successful read starts playback if requested.
    }

    /// Say how loud each second is that reaches the output's mixer. The volume comes after that, so it
    /// says so for a muted song, too.
    private static func traceSound(of graph: SessionAudioGraph) {
        let rate = graph.format.sampleRate
        var (sum, frames, second) = (0.0, 0, 0)
        graph.node.installTap(onBus: 0, bufferSize: 4096, format: nil) { @Sendable buffer, _ in
            guard let channels = buffer.floatChannelData else { return }
            for i in 0..<Int(buffer.frameLength) {
                for c in 0..<Int(buffer.format.channelCount) {
                    sum += Double(channels[c][i] * channels[c][i]) / Double(buffer.format.channelCount)
                }
            }
            frames += Int(buffer.frameLength)
            if frames >= Int(rate) {
                second += 1
                let level = 10 * log10(max(sum / Double(frames), 1e-12))
                FileHandle.standardError.write(
                    Data(String(format: "[blaze-audio mac] %.0f Hz, second %d: %.1f dB\n", rate, second, level).utf8))
                (sum, frames) = (0, 0)
            }
        }
    }

    /// Recover after the engine stopped out from under us — a device/format change
    /// (AVFoundation stops the engine and flushes scheduled buffers) or a sleep/wake
    /// (plan 1G). Restart the engine if needed, then re-prime from the current played
    /// position (a seek to "here" re-anchors the clock and refills, so audio doesn't
    /// jump forward by the flushed lookahead). No-op if already running and idle.
    private func reprimeAudio(reason: String) {
        latencyAsked = 0
        guard let engine = graph?.engine, !failed else { return }
        if !engine.isRunning, !resting {
            let err = BlazeCatchException { [engine] in try? engine.start() }
            if err != nil || !engine.isRunning {
                blazeTrace("session audio \(sessionId): engine restart failed after \(reason)")
                failed = true
                noOutput = true
                return
            }
        }
        blazeTrace("session audio \(sessionId): repriming after \(reason)")
        // Re-anchor + refill at the current spot (scheduled buffers were flushed).
        applySeek(sample().positionSecs)
    }

    /// Pull-and-schedule until the lookahead target is met. Main-actor; issues
    /// reads to the feeder queue within the shared budget. Called from finishOpen, buffer
    /// completions, seeks, and the pump.
    func topUp() {
        // `!switching`: a refill issued mid-switch would target the replacement
        // decoder under a stale generation — droppable but wasteful; the commit's
        // seek re-arms feeding.
        guard opened, !failed, !sourceDrained, !switching else { return }
        while let gen = lookahead.reserve() {
            decoder.read(chunkFrames) { [weak self] samples, state in
                MainActor.assumeIsolated {
                    self?.onRead(samples: samples, state: state, gen: gen)
                }
            }
        }
    }

    /// A feeder-queue read returned (main actor). Drop it if a seek superseded it,
    /// map its state (R12: Failed ≠ Eof), else deinterleave + schedule it.
    private func onRead(samples: [Float], state: UInt8, gen: UInt64) {
        guard gen == seekGen, !failed else { return }  // superseded / stopped
        if state == 2 {  // Failed — a decode error, distinct from a clean end (R12)
            failed = true
            return
        }
        if samples.isEmpty {
            lookahead.complete(gen)
            if state == 3 {
                // Transient stall (slow network read, plan 1G): rebuffer and keep
                // trying — the pump re-tops-up. NOT end-of-stream.
                rebuffering = true
                topUp()
            } else {
                sourceDrained = true  // clean EOF (state 1), or as far as it can be played (4)
                endedEarly = state == 4
            }
            return
        }
        rebuffering = false  // a chunk landed — the stall (if any) is over
        let ch = Int(channels)
        var (skipped, options) = (0, AVAudioPlayerNodeBufferOptions())
        if let turn {
            // Should it come too late, what plays goes on, and the turn is taken further on. When this
            // Mac is too busy for that, the new sound joins in where it is by now.
            let soonest = (renderedFrames() ?? 0) + (paused ? 0 : soon / 2)
            skipped = Int(max(soonest - turn.at, 0))
            if skipped > 0, late < 3 {
                late += 1
                self.turn = nil
                return startTurn(instead: true)
            }
            guard skipped < samples.count / max(ch, 1) else {
                lookahead.complete(gen)
                return startOver()
            }
            timeline.turn(
                at: turn.at + Int64(skipped), after: turn.after, place: turn.place, speed: Double(turn.speed))
            (options, timed) = (.interrupts, true)
            traceTurn(turn.at, skipped)
        }
        let frames = samples.count / max(ch, 1) - skipped
        guard ch > 0, frames > 0, let format, let node = graph?.node,
            let buf = AVAudioPCMBuffer(
                pcmFormat: format, frameCapacity: AVAudioFrameCount(frames)),
            let dst = buf.floatChannelData
        else {
            failed = true
            return
        }
        // Deinterleave the decoded chunk into the standard format's planes.
        samples.withUnsafeBufferPointer { src in
            for c in 0..<ch {
                let plane = dst[c]
                for i in 0..<frames { plane[i] = src[(i + skipped) * ch + c] }
            }
        }
        buf.frameLength = AVAudioFrameCount(frames)
        let first = timeline.needsBuffer
        let rendered = renderedFrames() ?? 0
        var start = timed ? AVAudioTime(sampleTime: timeline.supplied, atRate: rate) : nil
        let restart = timeline.append(frames: frames, rendered: rendered, rate: rate)
        if restart {
            // No queued PCM remains. Reset the node's time origin so the silence
            // during an underrun can't permanently pull video ahead of audio.
            blazeTrace("session audio underrun, resuming at \(timeline.anchor)s")
            stopNode()
            start = nil
        }
        let scheduleError = BlazeCatchException { [node] in
            node.scheduleBuffer(buf, at: start, options: options) { [weak self] in
                // The node's completion fires on an AVAudioEngine thread, NOT main.
                Task { @MainActor [weak self] in
                    guard let self, self.lookahead.complete(gen) else { return }
                    self.topUp()
                }
            }
        }
        if scheduleError != nil {
            failed = true
            return
        }
        if !paused && (first || restart) {
            startNode()
            nextClockReport = 0  // a picture may be waiting for this
        }
        if let turned = turn {
            (turn, turning, late) = (nil, false, 0)
            // Pressed again meanwhile.
            if turned.speed != speed { startTurn() }
        }
        topUp()
    }

    /// Session entered `Playing` (or replay after a seek) — start/resume rendering.
    /// Before open completes this just records intent; `finishOpen` starts the node.
    func resume() {
        paused = false
        nextClockReport = 0
        guard opened, !failed else { return }
        startNode()
    }

    private func startNode() {
        // play() on an empty node starts counting silence before the decoder returns.
        guard !timeline.needsBuffer, !switching, let graph, !graph.node.isPlaying else { return }
        rest?.cancel()
        rest = nil
        guard !resting else { return wake(graph) }
        if BlazeCatchException({ graph.node.play() }) != nil { failed = true }
    }

    private func restSoon() {
        guard rest == nil, !resting, opened else { return }
        rest = Task { [weak self] in
            try? await Task.sleep(for: Self.restAfter)
            guard !Task.isCancelled, let self else { return }
            self.rest = nil
            guard let engine = self.graph?.engine, engine.isRunning, !self.failed, !self.switching,
                self.paused || self.sample().state == 4
            else { return }
            _ = self.renderedFrames()  // It doesn't say once the engine rests.
            self.resting = true
            engine.pause()
        }
    }

    private func wake(_ graph: SessionAudioGraph) {
        guard !waking else { return }
        waking = true
        decoder.start(graph) { [weak self] in
            guard let self, !self.failed else { return }
            (self.waking, self.resting) = (false, false)
            guard graph.engine.isRunning else {
                (self.failed, self.noOutput) = (true, true)
                return
            }
            if self.paused { self.restSoon() } else { self.startNode() }
        }
    }

    /// Session paused / rebuffering — freeze (keeps position; the clock freezes
    /// with `playerTime`).
    func pause() {
        paused = true
        _ = renderedFrames()
        graph?.node.pause()
        nextClockReport = 0  // where it stopped is known now
        restSoon()
    }

    /// Stop the node, which also sets its time back to zero.
    private func stopNode() {
        lastRendered = nil
        timed = false
        graph?.node.stop()
    }

    func setGain(_ gain: Float) {
        self.gain = gain
        graph?.node.volume = muted ? 0 : gain
    }

    /// Mute in place: volume only, so rendering (and the clock) keeps running and
    /// A/V sync is mute-independent — the same posture as the Windows player.
    func setMuted(_ muted: Bool) {
        self.muted = muted
        graph?.node.volume = muted ? 0 : gain
    }

    /// Seek: stop the node (flushes scheduled buffers AND resets its sample time to
    /// zero), bump the generation so in-flight reads are dropped, reposition the
    /// Rust decoder off-main, re-anchor the epoch at the landing, and refill. The
    /// core treats the next near-target clock sample as the ack. A seek before open
    /// is deferred to `finishOpen`.
    func seek(toSeconds target: Double) {
        guard !failed else { return }
        guard opened else {
            pendingSeek = target
            return
        }
        applySeek(target)
    }

    private func applySeek(_ target: Double) {
        jump(to: target) { [decoder] in decoder.seek(target, then: $0) }
    }

    /// Drop what waits and go on from `place`, as near as `decoder` can get there.
    private func jump(to place: Double, by move: (@escaping @Sendable (Double) -> Void) -> Void) {
        lookahead.flush()
        // Pressed twice, it was still on its way to the first speed, and nobody would tell it the second one now.
        if turning { decoder.setSpeed(speed, from: place) { _ in } }
        (turn, turning) = (nil, false)
        restartTimeline(at: place)
        stopNode()
        sourceDrained = false
        rebuffering = false
        let gen = seekGen
        move { [weak self] anchor in
            MainActor.assumeIsolated {
                guard let self, gen == self.seekGen, !self.failed else { return }
                self.restartTimeline(at: anchor)
                self.topUp()
            }
        }
    }

    private func restartTimeline(at anchor: Double) {
        timeline = SessionAudioTimeline(anchor: anchor, speed: Double(speed))
    }

    /// Play faster or slower from the next moment on, not after what already waits.
    func setSpeed(_ speed: Float) {
        guard speed != self.speed, !failed else { return }
        let heard = sample().positionSecs
        self.speed = speed
        guard opened else { return }  // finishOpen says so
        guard !switching else {
            // The seek at the end of the switch starts the clock again.
            decoder.setSpeed(speed, from: heard) { _ in }
            return
        }
        if !turning { startTurn() }
    }

    /// Join sound at the new speed to what plays, a moment ahead. Stopping would be heard, and what's
    /// already on its way to the speakers can't be taken back: with Bluetooth that's a good part of
    /// a second.
    private func startTurn(instead: Bool = false) {
        guard let rendered = renderedFrames(), rendered < timeline.supplied, !rebuffering else {
            return startOver()
        }
        // Paused, it takes one for the next moment.
        let ahead = paused ? Int64(rate / 100) : soon * Int64(late + 1)
        let at = min(rendered + ahead, timeline.supplied)
        turning = true
        lookahead.flush()  // the reads and buffers for the old speed
        sourceDrained = false
        let (gen, speed) = (seekGen, speed)
        decoder.turn(speed, at: timeline.before + at, instead: instead) { [weak self] said in
            MainActor.assumeIsolated {
                guard let self, gen == self.seekGen, !self.failed else { return }
                guard let said else { return self.startOver() }
                self.turn = (at, said.after, said.place, speed)
                self.topUp()
            }
        }
    }

    /// The new speed from what's heard on, with a break. Nothing plays, or a turn has failed.
    private func startOver() {
        let (heard, speed) = (sample().positionSecs, speed)
        late = 0
        jump(to: heard) { [decoder] in decoder.setSpeed(speed, from: heard, then: $0) }
    }

    /// How many frames ahead the node still takes a change. It works ahead by a few of the output's
    /// buffers, which are long for some headphones.
    private var soon: Int64 {
        var (frames, size) = (UInt32(512), UInt32(MemoryLayout<UInt32>.size))
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioDevicePropertyBufferFrameSize, mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain)
        guard let output = graph?.engine.outputNode else { return Int64(rate / 5) }
        AudioObjectGetPropertyData(output.auAudioUnit.deviceID, &address, 0, nil, &size, &frames)
        let hertz = max(output.outputFormat(forBus: 0).sampleRate, 8000)
        return Int64((0.06 + 4 * Double(frames) / hertz) * rate)
    }

    private static let tracesTurns = ["PB_PERF", "PB_AUDIO_TRACE"].contains {
        !["", "0"].contains(ProcessInfo.processInfo.environment[$0] ?? "")
    }

    /// `PB_PERF=1`: when a new speed is heard, and whether it came in time.
    private func traceTurn(_ at: Int64, _ skipped: Int) {
        guard Self.tracesTurns, let turn, let graph else { return }
        let left = Double(at - (renderedFrames() ?? 0)) / rate
        let output = graph.engine.outputNode.presentationLatency
        let line = String(
            format: "[blaze-audio mac] speed %.2f: ready %.0f ms ahead, heard in %.0f ms, output latency %.0f ms, "
                + "taken back %d times, left out %.0f ms\n",
            turn.speed, left * 1000, (left + output) * 1000, output * 1000, late, Double(skipped) / rate * 1000)
        FileHandle.standardError.write(Data(line.utf8))
    }

    // MARK: - Audio-track switching (task #99 / macos-video-smoothness §2)

    /// Switch playback to container audio stream `ffStream` — the
    /// **switch-as-rebuffer transaction**. The decoder re-opens on the feeder
    /// queue (serialized behind any in-flight op); while it does, `sample()`
    /// reports Buffering at the captured playhead, which the core treats as a
    /// transient stall: the video keeps playing, no clock correction is applied,
    /// and audio rejoins at the playhead once the switch commits.
    ///
    /// `then(ok)` runs on the main actor. `ok == false` means the previous track
    /// is (still) playing — a failed switch costs the choice, not the sound
    /// (task #99's confirmed-switch rule). Steps and their failure handling:
    /// refusal → re-prime the old track at the playhead; a format rebuild failure
    /// after the decoder was replaced → roll back to the old stream + re-prime;
    /// a rollback failure → latch `failed` (the core's permanent silent fallback —
    /// playback never dies with the audio).
    /// `pictureAt` is the picture's place, in seconds: where to join when the old track has ended.
    func switchTrack(
        ffStream: Int, pictureAt: Double, then: @escaping @Sendable (Bool) -> Void
    ) {
        switch AudioSwitchPolicy.entry(
            opened: opened, failed: failed, switching: switching,
            activeStream: activeAudioStream, requested: ffStream)
        {
        case .refuse:
            then(false)
            return
        case .confirmNoOp:
            then(true) // already playing it — confirm, don't churn the graph
            return
        case .proceed:
            break
        }
        // Capture BEFORE stopping the node: node.stop() collapses the player time.
        let heard = sample()
        let playhead = AudioSwitchPolicy.start(
            ended: heard.state == 4, sound: heard.positionSecs, picture: pictureAt)
        let oldStream = activeAudioStream
        switching = true
        switchPlayhead = playhead
        (turn, turning) = (nil, false)
        lookahead.flush() // superseded reads/seeks die before touching the graph
        let gen = seekGen
        stopNode() // flush the old track's lookahead — it must not play over the switch
        restartTimeline(at: playhead)
        sourceDrained = false
        rebuffering = false
        decoder.setTrack(ffStream) { [weak self] ok, rate, channels, stream in
            MainActor.assumeIsolated {
                guard let self, !self.failed else {
                    then(false)
                    return
                }
                self.commitSwitch(
                    ok: ok, rate: rate, channels: channels, stream: stream,
                    playhead: playhead, gen: gen, oldStream: oldStream, then: then)
            }
        }
    }

    /// The main-actor commit half of [`switchTrack`]: attempt the format
    /// reconcile, then act on the [`AudioSwitchPolicy`] decision (the pure,
    /// BlazeSeek-tested table — supersession, rollback, and reporting rules live
    /// there, not here).
    private func commitSwitch(
        ok: Bool, rate: UInt32, channels: UInt32, stream: Int,
        playhead: Double, gen: UInt64, oldStream: Int?,
        then: @escaping @Sendable (Bool) -> Void
    ) {
        let reconciled = ok && reconcileFormat(rate: rate, channels: channels)
        let d = AudioSwitchPolicy.commit(
            setTrackOk: ok, reconciled: reconciled, genCurrent: gen == seekGen,
            actualStream: stream >= 0 ? stream : nil)
        if !ok {
            blazeTrace("session audio \(sessionId): track switch refused — keeping the old track")
        } else if reconciled {
            blazeTrace("session audio \(sessionId): switched to stream \(stream) @ \(rate) Hz")
        }
        applySwitchDecision(d, playhead: playhead, gen: gen, oldStream: oldStream, then: then)
    }

    /// Act on one policy decision: rollback first (the transaction stays open),
    /// else cache/latch, close the transaction, seek, and report.
    private func applySwitchDecision(
        _ d: AudioSwitchDecision, playhead: Double, gen: UInt64, oldStream: Int?,
        then: @escaping @Sendable (Bool) -> Void
    ) {
        if d.rollBack {
            rollBackSwitch(playhead: playhead, gen: gen, oldStream: oldStream, then: then)
            return
        }
        if let stream = d.newActiveStream {
            activeAudioStream = stream // what is actually playing — never the request
        }
        if d.latchFailed {
            failed = true // permanent silent fallback (plan 1G posture); video plays on
        }
        switching = false
        if d.seekToPlayhead {
            // The (re-)opened decoder starts at ZERO — the seek to the playhead is
            // mandatory (resume-where-the-picture-is), and it re-arms feeding.
            applySeek(playhead)
        }
        if let ok = d.reportOk { then(ok) }
    }

    /// The format rebuild failed after the decoder was already replaced — put the
    /// old stream back and re-prime it; if even that fails, the policy latches
    /// `failed` and the session degrades to silent (video plays on).
    private func rollBackSwitch(
        playhead: Double, gen: UInt64, oldStream: Int?,
        then: @escaping @Sendable (Bool) -> Void
    ) {
        blazeTrace("session audio \(sessionId): switch format rebuild failed — rolling back")
        guard let oldStream else {
            let d = AudioSwitchPolicy.rollback(
                canRollBack: false, setTrackOk: false, reconciled: false,
                genCurrent: gen == seekGen, actualStream: nil)
            applySwitchDecision(d, playhead: playhead, gen: gen, oldStream: nil, then: then)
            return
        }
        decoder.setTrack(oldStream) { [weak self] ok, rate, channels, stream in
            MainActor.assumeIsolated {
                guard let self, !self.failed else {
                    then(false)
                    return
                }
                let reconciled = ok && self.reconcileFormat(rate: rate, channels: channels)
                let d = AudioSwitchPolicy.rollback(
                    canRollBack: true, setTrackOk: ok, reconciled: reconciled,
                    genCurrent: gen == self.seekGen, actualStream: stream >= 0 ? stream : nil)
                self.applySwitchDecision(
                    d, playhead: playhead, gen: gen, oldStream: nil, then: then)
            }
        }
    }

    /// Re-derive the engine connection for a (possibly) new source format. A
    /// no-op when rate/channels are unchanged (switching between same-format
    /// tracks — common for language dubs). Returns `false` on any failure; the
    /// caller owns rollback. Shielded: AVFAudio reports failure by NSException.
    private func reconcileFormat(rate: UInt32, channels: UInt32) -> Bool {
        if Double(rate) == self.rate && channels == self.channels { return true }
        guard rate > 0, channels > 0, channels <= 2,
            let format = AVAudioFormat(
                standardFormatWithSampleRate: Double(rate),
                channels: AVAudioChannelCount(channels))
        else { return false }
        guard let graph else { return false }
        let err = BlazeCatchException { [engine = graph.engine, node = graph.node] in
            engine.disconnectNodeOutput(node)
            engine.connect(node, to: engine.mainMixerNode, format: format)
        }
        guard err == nil else { return false }
        self.format = format
        self.rate = Double(rate)
        self.channels = channels
        return true
    }

    private func renderedFrames() -> Int64? {
        guard let node = graph?.node, let time = node.lastRenderTime, let player = node.playerTime(forNodeTime: time),
              player.isSampleTimeValid else { return lastRendered }
        lastRendered = player.sampleTime
        return player.sampleTime
    }

    private var nextClockReport: TimeInterval = 0
    private var lastReported = -1.0

    /// Preroll needs the result of the asynchronous open on the first available
    /// tick. Reporting Opening would consume the first 250 ms slot with no
    /// usable clock. Once ready, keep the normal four updates per second.
    func pollClock(at now: TimeInterval) -> (state: UInt8, positionSecs: Double, latencySecs: Double?)? {
        guard opened || failed, now >= nextClockReport else { return nil }
        // A short song's place on the waveform would jump otherwise.
        let step = length / 1280 / Double(speed)
        nextClockReport = now + (length > 0 ? min(max(step, 1 / 60), 0.25) : 0.25)
        topUp()
        let sample = sample()
        // The picture changes its speed with the sound. And until it's heard after a start, what moves with
        // the music waits.
        let starts = sample.state == 3 || sample.state == 1 && sample.positionSecs == lastReported
        if !paused, starts || sample.state == 1 && heardSpeed != speed { nextClockReport = now }
        lastReported = sample.positionSecs
        if sample.state == 4 { restSoon() }
        return sample
    }

    /// How long the output takes from here to the ear. Asking takes the system a while, so it's asked once
    /// a second.
    private var latency: Double {
        let now = CACurrentMediaTime()
        if now - latencyAsked > 1, let output = graph?.engine.outputNode {
            (latencyAsked, lastLatency) = (now, output.presentationLatency)
        }
        return lastLatency
    }

    /// How fast what's heard goes. A new speed takes a moment to get to the speakers.
    var heardSpeed: Float {
        guard let rendered = renderedFrames() else { return speed }
        return Float(timeline.speed(rendered: rendered, rate: rate, latency: latency))
    }

    /// One clock sample: (state, played position, measured output latency in seconds). The position is the
    /// rendered sample time since the last anchor minus the output's presentation
    /// latency — the plan's "position actually played", not PCM bytes written.
    /// States: 0 Opening, 1 Playing, 2 Paused, 3 Buffering, 4 Ended, 5 Failed, and for a song 6: there's
    /// no audio output. A film just plays on without sound.
    func sample() -> (state: UInt8, positionSecs: Double, latencySecs: Double?) {
        if failed { return (isSong && noOutput ? 6 : 5, timeline.anchor, nil) }  // Failed
        guard graph != nil else { return (0, 0, nil) }  // Opening — the async open is still in flight
        // A track switch in flight: Buffering at the captured playhead (the node is
        // stopped, so the live player time would read 0). The core applies no clock
        // corrections on a Buffering sample — video plays on, audio rejoins at the
        // playhead when the transaction commits (macos-video-smoothness §2).
        if switching { return (3, switchPlayhead, nil) }
        let rendered = renderedFrames()
        let outputLatency = rendered.map { _ in latency }
        let position = timeline.position(rendered: rendered ?? 0, rate: rate, latency: outputLatency ?? 0)
        // A transient stall (slow network read): report Buffering at the frozen
        // position so the core doesn't treat the stalled clock as authoritative
        // (plan 1G) — it re-anchors when a chunk lands and playback resumes.
        if waking || !sourceDrained && (rebuffering || (!paused && timeline.needsBuffer)) {
            return (3, position, outputLatency)
        }
        // Ended only on a CLEAN drain (Eof): a Failed read latched `failed` above,
        // so a corrupt tail reports Failed, never a silent Ended (R12).
        let heard = !isSong || timeline.heardAll(
            rendered: rendered ?? 0, rate: rate, latency: outputLatency ?? 0)
        if sourceDrained && lookahead.isEmpty && heard { return (4, position, outputLatency) }  // Ended
        return (paused ? 2 : 1, position, outputLatency)  // Paused : Playing
    }

    /// Full teardown: gate stragglers, stop rendering, drop the engine. The Rust
    /// decoder is freed by `OwnedAudioDecoder.deinit` when this player (its sole
    /// owner) deallocates — exactly once, on the feeder queue, after any in-flight
    /// read finishes. Never blocks the main actor.
    func stop() {
        failed = true  // gates any straggler completion / decoder / reprime callback
        rest?.cancel()
        removeReprimeObservers()
        stopNode()
        graph?.engine.stop()
        graph = nil
    }

    private func removeReprimeObservers() {
        if let configObs {
            NotificationCenter.default.removeObserver(configObs)
            self.configObs = nil
        }
        if let wakeObs {
            NSWorkspace.shared.notificationCenter.removeObserver(wakeObs)
            self.wakeObs = nil
        }
    }

    deinit {
        // Safety net if `stop()` wasn't called (the observers hold `[weak self]`, so
        // they can't keep this alive, but removing them stops stale fires promptly).
        if let configObs { NotificationCenter.default.removeObserver(configObs) }
        if let wakeObs { NSWorkspace.shared.notificationCenter.removeObserver(wakeObs) }
    }
}
