import BlazeMacFfi
import XCTest

@testable import BlazeViewerMac

/// The whole way from a file to the Transcript tab, with macOS's own engine: `BLAZE_SPEECH_FILE=<recording or
/// video>`, and a `HOME` of its own, since opening a file remembers its folder.
final class SpeechChainTests: XCTestCase {
    func testAFileIsTranscribedInTheTab() throws {
        let environment = ProcessInfo.processInfo.environment
        guard let file = environment["BLAZE_SPEECH_FILE"], environment["HOME"]?.contains("/scratchpad/") == true else {
            throw XCTSkip("no file, or the real home")
        }
        guard SpeechShim.isAvailable() else { throw XCTSkip("no speech engine on this Mac") }
        let core = AppCoreHandle(800, 600, 2)
        core.open_path(file)
        let until = { (what: String, seconds: Double, done: () -> Bool) in
            let end = Date(timeIntervalSinceNow: seconds)
            while !done(), Date() < end {
                core.tick()
                while core.next_effect() != nil {}
                Thread.sleep(forTimeInterval: 0.01)
            }
            XCTAssertTrue(done(), what)
        }
        until("the tab", 10) { Array(core.inspector_tabs()).contains(3) }
        core.inspector_show_tab(3)
        let start = Date()
        until("words", 20) { !core.transcript_paragraphs().isEmpty }
        print("CHAIN first words after \(Date().timeIntervalSince(start))")
        until("a minute of it", 20) { core.transcript_status().toString() != "Listening…" && core.transcript_paragraphs().count > 3 }
        // The second is for a video that has its own.
        until("the rest", 3) { ["All transcribed", "From the video's subtitles"].contains(core.transcript_status().toString()) }
        print("CHAIN \(core.transcript_status().toString()) after \(Date().timeIntervalSince(start))")
        let headings = core.transcript_headings().map { $0.as_str().toString() }
        for (i, text) in core.transcript_paragraphs().enumerated() {
            print("CHAIN \(headings[i * 2]) | \(headings[i * 2 + 1]) | \(text.as_str().toString())")
        }
    }
}
