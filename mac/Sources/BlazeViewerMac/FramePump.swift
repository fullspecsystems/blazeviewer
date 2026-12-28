import AppKit
import QuartzCore

/// The frame pump (NS1 item 7): a `CADisplayLink` synchronized to the display the canvas
/// view is on (via `NSView.displayLink`, macOS 14+), driving `CoreModel.pump()` — one
/// tick + effect drain per refresh — while the engine has work, and **paused when idle**
/// (on-demand rendering; the core's `SetWake` deadlines schedule precise off-link wakes).
///
/// The display says nothing to a window that nobody sees: hidden, minimized, covered, or the display is asleep. Then a timer
/// stands in for it, or a folder of music would stop after the song that's playing, and a transcript after its next piece.
///
/// A small NSObject wrapper because CADisplayLink wants a target/selector; the link
/// retains its target, so `invalidate()` (called by the canvas view on detach) breaks
/// the cycle.
final class FramePump: NSObject {
    /// How long the display may be quiet before the timer steps in.
    static let quiet = 0.05

    private var link: CADisplayLink?
    private var standIn: Timer?
    private var lastTick = 0.0
    private let tick: @MainActor () -> Void
    #if BLAZE_MOVIE_LAB
    @MainActor private(set) var lastDisplayTick = 0.0
    #endif

    @MainActor
    convenience init(view: NSView, model: CoreModel) {
        self.init(view: view) { [weak model] in
            guard let model else { return }
            guard blazeTraceEnabled else {
                model.pump()
                return
            }
            let t0 = DispatchTime.now().uptimeNanoseconds
            model.pump()
            model.recordPumpTick(DispatchTime.now().uptimeNanoseconds &- t0)
        }
    }

    @MainActor
    init(view: NSView, tick: @escaping @MainActor () -> Void) {
        self.tick = tick
        super.init()
        let link = view.displayLink(target: self, selector: #selector(fire(_:)))
        link.add(to: .main, forMode: .common)
        self.link = link
        paused = false
    }

    @objc private func fire(_ link: CADisplayLink) {
        MainActor.assumeIsolated {
            lastTick = CACurrentMediaTime()
            #if BLAZE_MOVIE_LAB
            lastDisplayTick = lastTick
            #endif
            tick()
        }
    }

    private func watch() {
        guard standIn == nil, link != nil else { return }
        let timer = Timer(timeInterval: Self.quiet, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, CACurrentMediaTime() - self.lastTick >= Self.quiet else { return }
                self.tick()
            }
        }
        timer.tolerance = Self.quiet / 5
        RunLoop.main.add(timer, forMode: .common)
        standIn = timer
    }

    private func stopWatching() {
        standIn?.invalidate()
        standIn = nil
    }

    /// Pause = idle (no per-frame ticks); resumed by input or a SetWake deadline.
    var paused: Bool {
        get { link?.isPaused ?? true }
        set {
            link?.isPaused = newValue
            if newValue { stopWatching() } else { watch() }
        }
    }

    func invalidate() {
        stopWatching()
        link?.invalidate()
        link = nil
    }
}
