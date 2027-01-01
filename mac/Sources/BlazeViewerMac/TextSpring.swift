import AppKit

/// How a text goes on past its beginning or end under two fingers, and springs back, as everything in a scroll view does (the owner, 2027-01-01: a Markdown page
/// did, and a text file stopped dead). The text itself knows nothing of it: `over` is how far its picture is moved.
struct TextSpring {
    /// How far past the end it's drawn. Down is more than 0.
    private(set) var over: CGFloat = 0
    /// How far the fingers have pulled it.
    private(set) var pulled: CGFloat = 0
    private var springs: (from: CGFloat, speed: CGFloat, since: TimeInterval)?
    /// The momentum that's left after a spring would shake it. It's passed over until the fingers come back.
    private(set) var ignoresGlide = false

    private static let gives: CGFloat = 0.55
    /// A critically damped spring: it comes back once, and quickly.
    private static let strength: CGFloat = 14
    private static let fastest: CGFloat = 4000

    var isSpringing: Bool { springs != nil }

    /// The further, the harder it pulls.
    private static func drawn(_ pulled: CGFloat, _ height: CGFloat) -> CGFloat {
        let far = abs(pulled) * gives / height
        return (pulled < 0 ? -1 : 1) * height * (1 - 1 / (far + 1))
    }

    /// The fingers are on the pad. It stays where it is under them, also on its way back.
    mutating func touch(height: CGFloat) {
        ignoresGlide = false
        guard springs != nil else { return }
        springs = nil
        let part = min(abs(over) / height, 0.95)
        pulled = (over < 0 ? -1 : 1) * (1 / (1 - part) - 1) * height / Self.gives
    }

    /// The fingers move by `y` while it's past an end. What's left of that once it's back is for the text.
    mutating func pull(by y: CGFloat, height: CGFloat) -> CGFloat {
        let new = pulled + y
        guard pulled == 0 || new * pulled > 0 else {
            (pulled, over) = (0, 0)
            return new
        }
        pulled = new
        over = Self.drawn(new, height)
        return 0
    }

    /// The fingers are gone, or the momentum has come to the end with this speed, in points per second.
    mutating func letGo(speed: CGFloat = 0, at now: TimeInterval) {
        guard over != 0 || speed != 0 else { return }
        springs = (over, min(max(speed, -Self.fastest), Self.fastest), now)
        (pulled, ignoresGlide) = (0, true)
    }

    /// Where it is now. Returns whether it goes on.
    mutating func move(to now: TimeInterval) -> Bool {
        guard let (from, speed, since) = springs else { return false }
        let t = CGFloat(max(now - since, 0))
        over = (from + (speed + Self.strength * from) * t) * exp(-Self.strength * t)
        if t > 0.1, abs(over) < 0.3 { (over, springs) = (0, nil) }
        return springs != nil
    }

    mutating func stop() { self = TextSpring() }

    /// Another text is here. What's left of the speed was for the last one.
    mutating func rest() {
        stop()
        ignoresGlide = true
    }
}
