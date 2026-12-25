/// A slot covers one read and the buffer it produces. A seek invalidates both kinds of
/// callback, including the completions that AVAudioPlayerNode.stop() itself delivers.
struct SessionAudioQueue {
    private(set) var generation: UInt64 = 0
    private var count = 0
    var isEmpty: Bool { count == 0 }

    mutating func reserve() -> UInt64? {
        guard count < 3 else { return nil }  // three quarter-second chunks
        count += 1
        return generation
    }

    @discardableResult
    mutating func complete(_ ticket: UInt64) -> Bool {
        guard generation == ticket else { return false }
        precondition(count > 0)
        count -= 1
        return true
    }

    mutating func flush() {
        generation &+= 1
        count = 0
    }
}

/// A player node's sample time advances through silence after the last buffer runs out.
/// Limit the media clock to actual PCM, and start a fresh node timeline on the next refill.
struct SessionAudioTimeline {
    private(set) var anchor: Double
    /// Seconds of the film for each second that's heard.
    let speed: Double
    private var supplied: Int64 = 0
    var needsBuffer: Bool { supplied == 0 }

    init(anchor: Double, speed: Double = 1) {
        self.anchor = anchor
        self.speed = speed
    }

    func position(rendered: Int64, rate: Double, latency: Double) -> Double {
        anchor + speed * min(Double(supplied) / rate, max(0, Double(rendered) / rate - latency))
    }

    /// Whether everything supplied so far has left the speakers.
    func heardAll(rendered: Int64, rate: Double, latency: Double) -> Bool {
        Double(rendered) / rate - latency >= Double(supplied) / rate
            || needsBuffer
    }

    /// True if the caller must stop the exhausted node before scheduling this buffer.
    mutating func append(frames: Int, rendered: Int64, rate: Double) -> Bool {
        let exhausted = rendered > supplied
        if exhausted {
            anchor += speed * Double(supplied) / rate
            supplied = 0
        }
        supplied += Int64(frames)
        return exhausted
    }
}
