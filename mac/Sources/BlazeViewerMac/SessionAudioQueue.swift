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
    /// Sound at one speed, from a frame of the node's time on.
    private struct Piece {
        var from: Int64
        /// In the film, in seconds.
        var place: Double
        /// Seconds of the film for each second that's heard.
        var speed: Double
    }

    private var pieces: [Piece]
    private(set) var supplied: Int64 = 0
    /// Frames that came from the decoder before the node's time last began at 0.
    private(set) var before: Int64 = 0
    var needsBuffer: Bool { supplied == 0 }
    var anchor: Double { pieces[0].place }

    init(anchor: Double, speed: Double = 1) {
        pieces = [Piece(from: 0, place: anchor, speed: speed)]
    }

    private func piece(at frame: Double) -> Piece {
        pieces.last { Double($0.from) <= frame } ?? pieces[0]
    }

    private func heard(rendered: Int64, rate: Double, latency: Double) -> Double {
        min(Double(supplied), max(0, Double(rendered) - latency * rate))
    }

    private func place(of frame: Double, rate: Double) -> Double {
        let piece = piece(at: frame)
        return piece.place + piece.speed * (frame - Double(piece.from)) / rate
    }

    func position(rendered: Int64, rate: Double, latency: Double) -> Double {
        place(of: heard(rendered: rendered, rate: rate, latency: latency), rate: rate)
    }

    /// How fast what's heard goes.
    func speed(rendered: Int64, rate: Double, latency: Double) -> Double {
        piece(at: heard(rendered: rendered, rate: rate, latency: latency)).speed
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
            let end = Double(supplied)
            let last = Piece(from: 0, place: place(of: end, rate: rate), speed: piece(at: end).speed)
            pieces = [last]
            before += supplied
            supplied = 0
        }
        supplied += Int64(frames)
        return exhausted
    }

    /// From the node's frame `at` on, what waits is replaced by sound at `speed`. The first `after`
    /// frames from the decoder still have the old one, and the next is at `place`.
    mutating func turn(at: Int64, after: Int64, place: Double, speed: Double) {
        supplied = at
        let from = max(after - before, 0)
        pieces.removeAll { $0.from >= from }
        pieces.append(Piece(from: from, place: place, speed: speed))
        pieces.removeFirst(max(pieces.count - 16, 0))  // long since heard
    }
}
