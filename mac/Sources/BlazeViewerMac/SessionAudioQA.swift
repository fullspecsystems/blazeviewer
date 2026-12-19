#if BLAZE_AV_SYNC_QA
// Compiled only by scripts/av-sync/check.py, into a disposable test app.
// Use the viewer's own commands. No cursor, keyboard or Accessibility automation.
import AppKit

extension CoreModel {
    @MainActor
    func exerciseSessionAudio() async {
        let env = ProcessInfo.processInfo.environment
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
}
#endif
