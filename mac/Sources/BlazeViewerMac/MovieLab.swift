#if BLAZE_MOVIE_LAB
#if !DEBUG
#error("The playback lab must only be compiled in a debug build.")
#endif
import AppKit
import QuartzCore

// Private, muted, single-case app driven by scripts/av-sync/soak.py.
// Test the real commands and renderer. No key events or system media controls.
extension CoreModel {
    @MainActor
    func runMovieLab() async {
        let env = ProcessInfo.processInfo.environment
        guard let seconds = Double(env["BLAZE_MOVIE_LAB"] ?? ""), seconds >= 10,
              let duration = Double(env["BLAZE_DURATION"] ?? ""), duration > 0 else { exit(64) }
        func event(_ s: String) {
            try? FileHandle.standardError.write(contentsOf: Data("SOAK \(s)\n".utf8))
        }
        func wait(_ seconds: Double) async {
            try? await Task.sleep(for: .seconds(seconds))
        }
        func seek(_ target: Double) {
            event("seek target=\(Int(1000 * target))")
            seekVideoFraction(target / duration)
        }
        event("boot pid=\(getpid())")
        let activity = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiatedAllowingIdleSystemSleep], reason: "Blaze playback diagnostics")
        defer { ProcessInfo.processInfo.endActivity(activity) }

        // Covered windows and sleeping displays can lose CADisplayLink ticks.
        // Label timer-driven intervals explicitly. They exercise decode, selection,
        // audio and rendering, but aren't evidence about physical display pacing.
        let pulse = Task { @MainActor in
            var last = 0.0
            var fallback = false
            while !Task.isCancelled {
                let now = CACurrentMediaTime()
                if let pump = framePump, !pump.paused {
                    if now - pump.lastDisplayTick > 0.25 {
                        fallback = true
                        self.pump()
                    }
                }
                if now - last >= 0.25 {
                    event("tick pos=\(Int(videoFraction * duration * 1000)) playing=\(videoPlaying ? 1 : 0) timer=\(fallback ? 1 : 0)")
                    last = now
                    fallback = false
                }
                try? await Task.sleep(for: .milliseconds(8))
            }
        }
        defer { pulse.cancel() }

        await wait(0.35)
        if let win = hostWindow {
            let scale = win.backingScaleFactor
            win.setContentSize(NSSize(width: 1282 / scale, height: 840 / scale))
        }
        await wait(2)
        event("start")
        if !videoShowing { toggleVideoPlay() }
        for _ in 0..<120 {
            if videoPlaying { break }
            await wait(0.1)
        }
        guard videoPlaying else {
            event("failed")
            NSApp.terminate(nil)
            return
        }
        event("playing")
        let start = CACurrentMediaTime()
        let remaining = { seconds - (CACurrentMediaTime() - start) }
        await wait(2)
        if env["BLAZE_SEQUENCE"] == "concert" {
            // Land just before the reported trouble spot. No other commands for
            // the rest of this case, so a delayed refill will be visible.
            seek(min(duration * 0.9, 58 * 60 + 30))
        } else if env["BLAZE_SEQUENCE"] == "exercise" {
            event("pause")
            toggleVideoPlay()
            await wait(1)
            event("resume")
            toggleVideoPlay()
            await wait(2)
            seek(duration * 0.52)
            await wait(4)
            if remaining() > 7 {
                for fraction in [0.20, 0.70, 0.13] {
                    seek(duration * fraction)
                    await wait(0.22)
                }
                await wait(4)
            }
            if remaining() > 14 {
                // Opening the menu can start a background catalog probe. Wait
                // for its answer before calling a slow share's menu empty.
                var rows = audioTrackRows()
                for _ in 0..<16 {
                    if !rows.isEmpty { break }
                    await wait(0.25)
                    rows = audioTrackRows()
                }
                event("tracks count=\(rows.count)")
                if let original = rows.first(where: { $0.active }),
                   let other = rows.last(where: { !$0.active }) {
                    for row in [other, original] {
                        event("switch")
                        selectAudioTrack(row.id)
                        await wait(5)
                        let ok = audioTrackRows().first(where: { $0.active })?.id == row.id
                        event("switched ok=\(ok ? 1 : 0)")
                    }
                }
            }
        }
        if remaining() > 0 { await wait(remaining()) }
        event("done")
        NSApp.terminate(nil)
    }
}
#endif
