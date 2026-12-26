// Plays a song in Quick Look (task #303). Simpler than the app's player: one file, one speed, no film to keep
// up with. It reads a second ahead on a queue of its own.
import AVFoundation
import BlazeCatch
import Foundation

@MainActor
final class SongPlayer {
    enum State { case paused, playing, ended, failed }
    private(set) var state = State.paused
    /// It has ended, or can't go on.
    var onChange: (() -> Void)?

    private let sound: Sound
    private let engine = AVAudioEngine()
    private let node = AVAudioPlayerNode()
    private let format: AVAudioFormat
    private let feeder = DispatchQueue(label: "ca.fullspec.BlazeViewer.QuickLook.Music.sound", qos: .userInitiated)
    /// Another number after each jump. What was read before it doesn't count any more.
    private var run = 0
    private var ready = false
    /// Where the node's own time began, in seconds.
    private var start = 0.0
    private var held = 0.0
    private var observer: NSObjectProtocol?

    /// Buffers that wait at the output, and how long each is.
    private static let ahead = 5
    private nonisolated static let step = 0.2

    init?(_ sound: Sound) {
        guard sound.rate > 0, (1...2).contains(sound.channels),
            let format = AVAudioFormat(standardFormatWithSampleRate: sound.rate, channels: AVAudioChannelCount(sound.channels))
        else { return nil }
        (self.sound, self.format) = (sound, format)
        engine.attach(node)
        // Another output, or it changed its rate: the engine has stopped.
        observer = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.outputChanged() }
        }
    }

    deinit {
        observer.map(NotificationCenter.default.removeObserver)
    }

    /// Where it is, as heard, in seconds.
    var time: Double {
        guard state == .playing, let rendered = node.lastRenderTime, let played = node.playerTime(forNodeTime: rendered)
        else { return held }
        let late = engine.outputNode.presentationLatency
        return max(start + Double(played.sampleTime) / played.sampleRate - late, start)
    }

    func toggle() {
        state == .playing ? pause() : play()
    }

    func play() {
        guard state != .playing, state != .failed else { return }
        if state == .ended { jump(to: 0) }
        guard open() else { return fail() }
        if !ready { fill() }
        state = .playing
        if BlazeCatchException({ self.node.play() }) != nil { fail() }
    }

    func pause() {
        guard state == .playing else { return }
        held = time
        state = .paused
        node.pause()
        engine.pause()
    }

    /// For good: the window is closing, or it shows another file.
    func stop() {
        pause()
        run += 1
        node.stop()
        engine.stop()
    }

    /// Go there and play, as a click on the waveform does in the app.
    func play(from time: Double) {
        guard state != .failed else { return }
        jump(to: time)
        state = .paused
        play()
    }

    private func jump(to time: Double) {
        run += 1
        node.stop()  // and forgets what it had
        (held, start, ready) = (time, time, false)
        (pending, ending) = (0, false)
        let sound = sound
        feeder.async { _ = sound.seek(to: time) }
    }

    private func open() -> Bool {
        if engine.isRunning { return true }
        var started = false
        let thrown = BlazeCatchException { [self] in
            if node.engine != nil, engine.outputConnectionPoints(for: node, outputBus: 0).isEmpty {
                engine.connect(node, to: engine.mainMixerNode, format: format)
            }
            started = (try? engine.start()) != nil
        }
        return thrown == nil && started
    }

    private func fill() {
        ready = true
        (0..<Self.ahead).forEach { _ in more(run) }
    }

    /// Read the next piece and queue it. When it has been taken, there's room for another one.
    private func more(_ run: Int) {
        let (sound, format) = (sound, format)
        feeder.async { [weak self] in
            let frames = AVAudioFrameCount(format.sampleRate * Self.step)
            var samples = [Float](repeating: 0, count: Int(frames) * sound.channels)
            var count = 0
            // The core may give less at a time than it's asked for.
            while count < Int(frames) {
                let read = samples.withUnsafeMutableBufferPointer { all in
                    sound.read(all.baseAddress! + count * sound.channels, frames: Int(frames) - count)
                }
                guard read > 0 else { break }
                count += read
            }
            let last = count < Int(frames)
            guard count > 0, let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: frames),
                let out = buffer.floatChannelData
            else {
                DispatchQueue.main.async { self?.queue(nil, last: true, run) }
                return
            }
            buffer.frameLength = AVAudioFrameCount(count)
            for channel in 0..<sound.channels {
                for i in 0..<count { out[channel][i] = samples[i * sound.channels + channel] }
            }
            let done = Filled(buffer)
            DispatchQueue.main.async { self?.queue(done, last: last, run) }
        }
    }

    private struct Filled: @unchecked Sendable {
        let buffer: AVAudioPCMBuffer
        init(_ buffer: AVAudioPCMBuffer) { self.buffer = buffer }
    }

    private func queue(_ filled: Filled?, last: Bool, _ run: Int) {
        guard run == self.run, state != .failed else { return }
        guard let filled else {
            // The end came right after a full piece, which has been queued already.
            if last { finish(after: pending, run) }
            return
        }
        pending += 1
        let thrown = BlazeCatchException { [self] in
            node.scheduleBuffer(filled.buffer, completionCallbackType: .dataPlayedBack) { [weak self] _ in
                DispatchQueue.main.async { self?.played(last: last, run) }
            }
        }
        if thrown != nil { fail() }
    }

    /// Pieces that wait or play.
    private var pending = 0
    private var ending = false

    private func played(last: Bool, _ run: Int) {
        guard run == self.run else { return }
        pending -= 1
        if last || ending && pending <= 0 { return end() }
        if !ending { more(run) }
    }

    private func finish(after pending: Int, _ run: Int) {
        ending = true
        if pending <= 0 { end() }
    }

    private func end() {
        guard state == .playing else { return }
        held = time
        state = .ended
        run += 1
        node.stop()
        engine.stop()  // or the Mac wouldn't go to sleep
        onChange?()
    }

    private func fail() {
        held = time
        state = .failed
        onChange?()
    }

    private func outputChanged() {
        guard state == .playing else { return }
        let place = time
        engine.disconnectNodeOutput(node)
        state = .paused
        jump(to: place)
        play()
    }
}
