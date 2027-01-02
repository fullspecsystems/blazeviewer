import AppKit

/// The viewer's title stays in sight (task #463).
///
/// SwiftUI owns the window's title bar, and with every update of its own it writes the title, the subtitle and the title's
/// visibility again. The visibility it writes is one it has found on the window. So once Blaze had hidden the title, in the
/// quick full screen, SwiftUI hid it again with every update for as long as the app ran, with a new file or without, and
/// Blaze showed it again in the next drain. For the frame between, AppKit laid the toolbar out without the title: the first
/// button stood beside the three round ones, more buttons came out of the » menu, and in the next frame all was back.
/// It looked like a title that blinks with every photo, and it began with the first F of a sitting (0.12.1 had it too).
///
/// Two things keep that from happening. Blaze hides the title only where there's a title bar to hide it from
/// (`wantsHidden`), so SwiftUI finds nothing to repeat. And this watches the window: a title that's hidden where it
/// shouldn't be is shown again inside the very call that hid it, before anything is laid out, whoever hid it.
///
/// It's a watch and no subclass: changing the class of a window that SwiftUI observes has crashed before
/// (`CoreModel.makeKeyableWhenBorderless`).
@MainActor
final class TitleLock {
    private weak var window: NSWindow?
    private var watch: NSKeyValueObservation?

    /// Whether the title may be hidden right now. `assertWindowChrome` says so with every drain.
    var mayHide = false

    /// Whether to count. Only with `PB_TITLE_LOCK=1`, and in tests.
    var counts = ProcessInfo.processInfo.environment["PB_TITLE_LOCK"] != nil
    /// How often a hidden title was shown again.
    private(set) var caught = 0
    private var said = (count: 0, at: 0.0)

    /// Whether Blaze itself hides the title: in the quick full screen, and only if the window had to keep its title bar
    /// there. Where there's none, nothing of it shows, and a hidden title would be what SwiftUI repeats afterwards.
    static func wantsHidden(quickFullScreen: Bool, titled: Bool) -> Bool {
        quickFullScreen && titled
    }

    /// Watches `window` from now on, and no other. Called whenever the window's looks are checked, as a viewer that's
    /// closed may come back as another window.
    func adopt(_ window: NSWindow) {
        guard self.window !== window else { return }
        watch?.invalidate()
        self.window = window
        watch = window.observe(\.titleVisibility) { [weak self] _, _ in
            // AppKit tells whoever watches on the thread that made the change, which for a window is the app's own.
            MainActor.assumeIsolated { self?.hold() }
        }
        hold()
    }

    private func hold() {
        guard !mayHide, let window, window.titleVisibility == .hidden else { return }
        if counts { caught += 1 }
        window.titleVisibility = .visible
    }

    /// With `PB_TITLE_LOCK=1`, says how often the title was shown again, at most once a second and only when that has
    /// grown. No names, no titles.
    func report(now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        guard counts, caught != said.count, now - said.at >= 1 else { return }
        let text = "PB title lock: a hidden title was shown again \(caught) times (\(caught - said.count) since the last line)\n"
        FileHandle.standardError.write(Data(text.utf8))
        said = (caught, now)
    }
}
