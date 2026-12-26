#if BLAZE_AV_SYNC_QA
// Compiled only by scripts/av-sync/check.py, into a disposable test app.
// Use the viewer's own commands. No cursor, keyboard or Accessibility automation.
import AVFoundation
import AppKit

extension CoreModel {
    @MainActor
    func exerciseSessionAudio() async {
        let env = ProcessInfo.processInfo.environment
        if let speeds = env["PB_QA_SPEEDS"] { return await exerciseSpeeds(speeds) }
        guard let seconds = Int(env["PB_QA_SECONDS"] ?? ""), seconds >= 30,
              let pairs = Int(env["PB_QA_PAIRS"] ?? ""), pairs >= 0 else { return }
        func wait(_ milliseconds: Int) async {
            try? await Task.sleep(for: .milliseconds(milliseconds))
        }
        await wait(1800)
        menuAction("play_pause")
        await wait(9000)  // Includes the delayed audio read and subsequent refill.
        menuAction("play_pause")
        await wait(1500)
        menuAction("play_pause")
        await wait(3000)
        seekVideoFraction(0.45)
        await wait(3000)
        seekVideoFraction(0.05)
        if pairs > 0 {
            await wait(2000)
            for _ in 0..<pairs {
                seekVideoFraction(0.65)
                await wait(180)
                seekVideoFraction(0.02)
                await wait(180)
            }
        }
        await wait((seconds - 15) * 1000)
        NSApp.terminate(nil)
    }

    /// "1.5:2000 2:30": play at 1.5 for two seconds, then at 2 for 30 ms. "pause" and "play" work, too.
    @MainActor
    private func exerciseSpeeds(_ steps: String) async {
        try? await Task.sleep(for: .seconds(2))
        menuAction("play_pause")
        try? await Task.sleep(for: .seconds(3))
        for step in steps.split(separator: " ") {
            let parts = step.split(separator: ":")
            if let speed = Float(parts[0]) { setPlaybackSpeed(speed) } else { menuAction("play_pause") }
            try? await Task.sleep(for: .milliseconds(Int(parts[1]) ?? 0))
        }
        NSApp.terminate(nil)
    }
}

extension SessionAudioGraph {
    /// Record what the node gives to the mixer, as raw 32-bit samples of the first channel.
    func record() {
        guard let path = ProcessInfo.processInfo.environment["PB_QA_RECORD"],
            FileManager.default.createFile(atPath: path, contents: nil),
            let file = FileHandle(forWritingAtPath: path)
        else { return }
        node.installTap(onBus: 0, bufferSize: 4096, format: nil) { @Sendable buffer, _ in
            guard let samples = buffer.floatChannelData?[0] else { return }
            file.write(Data(bytes: samples, count: Int(buffer.frameLength) * 4))
        }
    }
}
#endif
